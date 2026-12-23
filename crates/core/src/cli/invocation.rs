use super::file::{Arity, CliArg, CliFlag, Positional, ValueKind};
use super::names::{Choice, CommandPath, FlagName, LongFlag};
use super::review::{reads_file, ReviewedProfile, ValueForm};
use super::sandbox::{literal, ArgValue, Paths, ValueError};
use crate::confine::{AllowedRoots, ConfinedCwd, PathFacts, PathUse};
use serde_json::{Map, Value};
use std::ffi::OsString;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum InputReason {
    #[error("must be a JSON object")]
    NotAnObject,
    #[error("unknown argument; use a flag name without dashes or a positional name")]
    Unknown,
    #[error("is fixed by the operator")]
    Fixed,
    #[error("is required")]
    Missing,
    #[error("must be given when `{0}` is given")]
    MissingBefore(String),
    #[error("cannot be combined with `{0}`")]
    Conflict(String),
    #[error("must be {0}")]
    WrongType(&'static str),
    #[error("must be one of: {0}")]
    UnlistedChoice(String),
    #[error("must not start with `-`")]
    LeadingDash,
    #[error("must be a positive number")]
    NotPositive,
    #[error("must not read a file with `@`")]
    FileField,
    #[error("is required and must not be blank")]
    RequiredFlag,
    #[error("must be one JSON object given as text; `@file` and `-` are refused")]
    NotInlineObject,
    #[error("an `ffprobe` call needs an input file")]
    MissingInputFile,
    #[error(transparent)]
    Value(#[from] ValueError),
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{argument}: {reason}")]
pub struct InvocationError {
    pub argument: String,
    pub reason: InputReason,
}

impl InputReason {
    fn at(self, argument: impl Into<String>) -> InvocationError {
        InvocationError {
            argument: argument.into(),
            reason: self,
        }
    }
}

#[derive(Debug)]
enum Switch {
    Bare(String),
    Attached(LongFlag, ArgValue),
    Separate(String, ArgValue),
}

#[derive(Debug)]
pub struct Invocation {
    path: CommandPath,
    switches: Vec<Switch>,
    double_dash: bool,
    positionals: Vec<ArgValue>,
}

pub fn parse_invocation(
    profile: &ReviewedProfile,
    input: &Value,
    roots: &AllowedRoots,
    cwd: &ConfinedCwd,
    facts: &impl PathFacts,
) -> Result<Invocation, InvocationError> {
    let input = input
        .as_object()
        .ok_or_else(|| InputReason::NotAnObject.at("input"))?;
    let call = Call {
        profile,
        input,
        paths: Paths { roots, cwd, facts },
    };
    call.known_names()?;
    call.required_flags()?;
    let mut switches = call.fixed()?;
    for flag in &profile.command().flags {
        switches.extend(call.flag(flag)?);
    }
    let positionals = call.positionals()?;
    let has_input_file = !positionals.is_empty()
        || switches.iter().any(
            |switch| matches!(switch, Switch::Separate(name, _) if name == "-i" || name == "--i"),
        );
    if profile.needs_input_file() && !has_input_file {
        return Err(InputReason::MissingInputFile.at("input"));
    }
    Ok(Invocation {
        path: profile.path().clone(),
        switches,
        double_dash: profile.command().double_dash,
        positionals,
    })
}

pub fn to_argv(invocation: &Invocation) -> Vec<OsString> {
    let mut argv: Vec<OsString> = invocation
        .path
        .words()
        .iter()
        .map(|word| word.as_str().into())
        .collect();
    for switch in &invocation.switches {
        match switch {
            Switch::Bare(name) => argv.push(name.into()),
            Switch::Attached(long, value) => {
                let mut arg = OsString::from(format!("--{long}="));
                arg.push(render(value));
                argv.push(arg);
            }
            Switch::Separate(name, value) => argv.extend([name.into(), render(value)]),
        }
    }
    if invocation.double_dash && !invocation.positionals.is_empty() {
        argv.push("--".into());
    }
    argv.extend(invocation.positionals.iter().map(render));
    argv
}

fn render(value: &ArgValue) -> OsString {
    match value {
        ArgValue::Choice(choice) => choice.as_str().into(),
        ArgValue::Path(path) => path.as_path().into(),
        ArgValue::Number(number) => number.to_string().into(),
        ArgValue::Literal(text) => text.into(),
    }
}

pub(super) fn spelling(name: &FlagName) -> String {
    name.long()
        .map_or_else(|| name.to_string(), |long| format!("--{long}"))
}

fn has_leading_dash(input: &Value) -> bool {
    match input {
        Value::String(text) => text.starts_with('-'),
        Value::Number(number) => number.as_i64().is_some_and(|number| number < 0),
        _ => false,
    }
}

fn is_filled(input: &Value) -> bool {
    match input {
        Value::String(text) => !text.trim().is_empty(),
        Value::Array(items) => !items.is_empty() && items.iter().all(is_filled),
        Value::Bool(given) => *given,
        _ => true,
    }
}

fn text(input: &Value) -> Result<&str, InputReason> {
    input.as_str().ok_or(InputReason::WrongType("text"))
}

fn items(input: &Value) -> Result<&[Value], InputReason> {
    input
        .as_array()
        .map(Vec::as_slice)
        .ok_or(InputReason::WrongType("a list"))
}

struct Call<'a, F> {
    profile: &'a ReviewedProfile,
    input: &'a Map<String, Value>,
    paths: Paths<'a, F>,
}

impl<F: PathFacts> Call<'_, F> {
    fn known_names(&self) -> Result<(), InvocationError> {
        let command = self.profile.command();
        for key in self.input.keys() {
            let is_flag = command
                .flags
                .iter()
                .any(|flag| flag.name.input_names().contains(key));
            let is_arg = command
                .args
                .iter()
                .flat_map(Positional::args)
                .any(|arg| arg.name.as_str() == key);
            if is_flag || is_arg {
                continue;
            }
            let bare = key.trim_start_matches('-');
            let is_fixed = command
                .fixed
                .iter()
                .any(|(name, _)| name.input_names().contains(bare));
            return Err(if is_fixed {
                InputReason::Fixed.at(key)
            } else {
                InputReason::Unknown.at(key)
            });
        }
        Ok(())
    }

    fn required_flags(&self) -> Result<(), InvocationError> {
        for flag in self.profile.command().flags.iter().filter(|f| f.required) {
            let names = flag.name.input_names();
            let is_filled = names
                .iter()
                .filter_map(|name| self.input.get(name))
                .any(is_filled);
            if !is_filled {
                let names: Vec<String> = names.into_iter().collect();
                return Err(InputReason::RequiredFlag.at(names.join(" or ")));
            }
        }
        Ok(())
    }

    fn switch(&self, name: &FlagName, value: ArgValue) -> Switch {
        match self.profile.value_forms().get(name) {
            Some(ValueForm::LongEquals(long)) => Switch::Attached(long.clone(), value),
            _ => Switch::Separate(spelling(name), value),
        }
    }

    fn fixed(&self) -> Result<Vec<Switch>, InvocationError> {
        self.profile
            .command()
            .fixed
            .iter()
            .map(|(name, value)| match value {
                None => Ok(Switch::Bare(spelling(name))),
                Some(value) => self
                    .paths
                    .fixed(value)
                    .map(|value| self.switch(name, value))
                    .map_err(|error| InputReason::from(error).at(name.to_string())),
            })
            .collect()
    }

    fn flag(&self, flag: &CliFlag) -> Result<Vec<Switch>, InvocationError> {
        let names = flag.name.input_names();
        let mut given = names
            .iter()
            .filter_map(|name| Some((name, self.input.get(name)?)));
        let Some((name, input)) = given.next() else {
            return Ok(Vec::new());
        };
        if let Some((other, _)) = given.next() {
            return Err(InputReason::Conflict(name.clone()).at(other));
        }
        self.flag_values(flag, input)
            .map_err(|reason| reason.at(name))
    }

    fn flag_values(&self, flag: &CliFlag, input: &Value) -> Result<Vec<Switch>, InputReason> {
        let bare = || vec![Switch::Bare(spelling(&flag.name))];
        let Some(spec) = &flag.value else {
            return match input {
                Value::Bool(true) => Ok(bare()),
                Value::Bool(false) => Ok(Vec::new()),
                _ => Err(InputReason::WrongType("`true` or `false`")),
            };
        };
        let value = |input| self.flag_value(&flag.name, spec.kind(), input);
        match flag.arity {
            Arity::Many => items(input)?.iter().map(value).collect(),
            Arity::Optional if *input == Value::Bool(true) => Ok(bare()),
            Arity::Optional | Arity::One => Ok(vec![value(input)?]),
        }
    }

    fn flag_value(
        &self,
        name: &FlagName,
        kind: &ValueKind,
        input: &Value,
    ) -> Result<Switch, InputReason> {
        let is_attached = matches!(
            self.profile.value_forms().get(name),
            Some(ValueForm::LongEquals(_))
        );
        if !is_attached && has_leading_dash(input) {
            return Err(InputReason::LeadingDash);
        }
        if self.profile.has_api_fields(name) && input.as_str().is_some_and(reads_file) {
            return Err(InputReason::FileField);
        }
        Ok(self.switch(name, self.value(kind, input)?))
    }

    fn positionals(&self) -> Result<Vec<ArgValue>, InvocationError> {
        let mut values = Vec::new();
        let mut omitted: Option<String> = None;
        for positional in &self.profile.command().args {
            let (name, found) = self.positional(positional)?;
            match omitted {
                Some(earlier) if !found.is_empty() => {
                    return Err(InputReason::MissingBefore(name).at(earlier));
                }
                None if found.is_empty() => omitted = Some(name),
                _ => {}
            }
            values.extend(found);
        }
        Ok(values)
    }

    fn positional(
        &self,
        positional: &Positional,
    ) -> Result<(String, Vec<ArgValue>), InvocationError> {
        let args = positional.args();
        let mut given = args
            .iter()
            .filter_map(|arg| Some((arg, self.input.get(arg.name.as_str())?)));
        let Some((arg, input)) = given.next() else {
            let names: Vec<&str> = args.iter().map(|arg| arg.name.as_str()).collect();
            let names = names.join(" or ");
            return if args.iter().any(|arg| arg.arity == Arity::One) {
                Err(InputReason::Missing.at(names))
            } else {
                Ok((names, Vec::new()))
            };
        };
        if let Some((other, _)) = given.next() {
            return Err(InputReason::Conflict(arg.name.to_string()).at(other.name.as_str()));
        }
        let values = match arg.arity {
            Arity::Many => {
                items(input).and_then(|items| items.iter().map(|i| self.operand(arg, i)).collect())
            }
            Arity::One | Arity::Optional => self.operand(arg, input).map(|value| vec![value]),
        };
        let name = arg.name.to_string();
        match values {
            Ok(values) => Ok((name, values)),
            Err(reason) => Err(reason.at(name)),
        }
    }

    fn operand(&self, arg: &CliArg, input: &Value) -> Result<ArgValue, InputReason> {
        let value = self.value(&arg.kind, input)?;
        if self.profile.needs_positive_ids() && !matches!(value, ArgValue::Number(1..)) {
            return Err(InputReason::NotPositive);
        }
        if !self.profile.command().double_dash && has_leading_dash(input) {
            return Err(InputReason::LeadingDash);
        }
        Ok(value)
    }

    fn value(&self, kind: &ValueKind, input: &Value) -> Result<ArgValue, InputReason> {
        match kind {
            ValueKind::Literal => Ok(literal(text(input)?)?),
            ValueKind::JsonObject => {
                let text = text(input)?;
                serde_json::from_str::<Map<String, Value>>(text)
                    .map_err(|_| InputReason::NotInlineObject)?;
                Ok(literal(text)?)
            }
            ValueKind::File => Ok(self
                .paths
                .confine(Path::new(text(input)?), PathUse::ExistingFile)?),
            ValueKind::Directory => Ok(self
                .paths
                .confine(Path::new(text(input)?), PathUse::ExistingDirectory)?),
            ValueKind::Number => input
                .as_i64()
                .map(ArgValue::Number)
                .ok_or(InputReason::WrongType("a whole number")),
            ValueKind::Choice(choices) => {
                let text = text(input)?;
                let choices = choices.as_slice();
                let listed = choices.iter().find(|choice| choice.as_str() == text);
                listed.cloned().map(ArgValue::Choice).ok_or_else(|| {
                    let names: Vec<&str> = choices.iter().map(Choice::as_str).collect();
                    InputReason::UnlistedChoice(names.join(", "))
                })
            }
            ValueKind::Free | ValueKind::Path => Err(ValueError::Unreviewed.into()),
        }
    }
}
