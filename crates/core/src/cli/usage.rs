use super::file::{Arity, CliArg, CliFlag, Positional, ValueKind};
use super::help::ParseError;
use super::names::{InvalidName, NonEmpty, ValueName};

const MAX_NESTING: usize = 16;

#[derive(Default)]
pub struct Usage {
    pub args: Vec<Positional>,
    pub passthrough: bool,
}

pub fn parse_usage(
    text: &str,
    flags: &[CliFlag],
    has_subcommands: bool,
) -> Result<Usage, ParseError> {
    let mut usage = Usage::default();
    let mut tokens = split_top(text, char::is_whitespace).into_iter();
    while let Some(token) = tokens.next() {
        if token == "--" {
            usage.passthrough = true;
            break;
        }
        if token.starts_with('-') {
            let takes_value = flags
                .iter()
                .any(|flag| flag.name.is_spelled(token) && flag.value.is_some());
            if takes_value {
                tokens.next();
            }
            continue;
        }
        let mut slot = Slot::default();
        slot.collect(token, false, 0)?;
        slot.labels
            .retain(|(label, _)| !is_placeholder(label, has_subcommands));
        usage.passthrough |= slot.passthrough;
        usage.args.extend(slot.into_positional(None)?);
    }
    Ok(usage)
}

pub fn parse_argument(
    head: &str,
    kind: Option<ValueKind>,
) -> Result<Option<Positional>, ParseError> {
    let mut slot = Slot::default();
    slot.collect(head, false, 0)?;
    Ok(slot.into_positional(kind)?)
}

pub fn kind_from_label(label: &str) -> ValueKind {
    let label = label.to_lowercase();
    if matches!(
        label.as_str(),
        "int"
            | "int8"
            | "int16"
            | "int32"
            | "int64"
            | "uint"
            | "uint8"
            | "uint16"
            | "uint32"
            | "ints"
            | "number"
            | "num"
            | "n"
    ) {
        return ValueKind::Number;
    }
    match label.rsplit(['-', '_', ' ']).next() {
        Some("file" | "files" | "filename" | "path" | "paths" | "dir" | "directory") => {
            ValueKind::Path
        }
        _ => ValueKind::Free,
    }
}

pub fn split_top(text: &str, is_separator: impl Fn(char) -> bool) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0;
    for (index, c) in text.char_indices() {
        match c {
            '[' | '(' | '{' | '<' => depth += 1,
            ']' | ')' | '}' | '>' => depth = depth.saturating_sub(1),
            _ if depth == 0 && is_separator(c) => {
                parts.push(&text[start..index]);
                start = index + c.len_utf8();
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);
    parts
        .into_iter()
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect()
}

fn enclosed(text: &str) -> Option<(char, &str)> {
    let open = text.chars().next().filter(|c| "[({<".contains(*c))?;
    let mut depth = 0usize;
    for (index, c) in text.char_indices() {
        match c {
            '[' | '(' | '{' | '<' => depth += 1,
            ']' | ')' | '}' | '>' => depth = depth.saturating_sub(1),
            _ => {}
        }
        if depth == 0 {
            return (index + c.len_utf8() == text.len()).then(|| (open, &text[1..index]));
        }
    }
    None
}

fn is_placeholder(label: &str, has_subcommands: bool) -> bool {
    match label.to_lowercase().as_str() {
        "flag" | "flags" | "options" => true,
        "command" | "subcommand" => has_subcommands,
        _ => false,
    }
}

#[derive(Default)]
struct Slot<'a> {
    labels: Vec<(&'a str, bool)>,
    optional: bool,
    passthrough: bool,
}

impl<'a> Slot<'a> {
    fn collect(&mut self, text: &'a str, many: bool, depth: usize) -> Result<(), ParseError> {
        if depth > MAX_NESTING {
            return Err(ParseError::NestedTooDeep);
        }
        let text = text.trim();
        if text == "--" || text.starts_with("-- ") {
            self.passthrough = true;
            return Ok(());
        }
        let alternatives = split_top(text, |c| c == '|');
        if alternatives.len() > 1 {
            for alternative in alternatives {
                self.collect(alternative, many, depth + 1)?;
            }
        } else if text.starts_with('-') {
            self.optional |= text.len() > 1;
        } else if let Some(repeated) = text.strip_suffix("...") {
            self.collect(repeated, true, depth + 1)?;
        } else if let Some((open, inner)) = enclosed(text) {
            self.optional |= open == '[';
            self.collect(inner, many, depth + 1)?;
        } else if !text.is_empty() {
            self.labels.push((text, many || text == "args"));
        }
        Ok(())
    }

    fn into_positional(self, kind: Option<ValueKind>) -> Result<Option<Positional>, InvalidName> {
        let optional = self.optional;
        let mut args = self
            .labels
            .into_iter()
            .map(|(label, many)| {
                Ok(CliArg {
                    name: ValueName::from_label(label)?,
                    kind: kind.clone().unwrap_or_else(|| kind_from_label(label)),
                    arity: match (many, optional) {
                        (true, _) => Arity::Many,
                        (false, true) => Arity::Optional,
                        (false, false) => Arity::One,
                    },
                })
            })
            .collect::<Result<Vec<_>, InvalidName>>()?;
        if args.len() == 1 {
            return Ok(args.pop().map(Positional::One));
        }
        Ok(NonEmpty::try_from(args).ok().map(Positional::OneOf))
    }
}
