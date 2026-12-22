use super::file::{ArgValue as FileValue, CliFile, DefaultValue, Sandbox, ValueKind, ValueSpec};
use super::names::Choice;
use super::review::{command_field, review_file, ProfileError, ProfileErrors, ReviewedProfile};
use crate::confine::{
    parse_cwd, parse_path, parse_roots, AllowedRoots, ConfinedCwd, ConfinedPath, PathError,
    PathFacts, PathUse,
};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ValueError {
    #[error("{}", describe(*.0))]
    Path(PathError),
    #[error("must not contain a NUL character")]
    Nul,
    #[error("is not a reviewed kind of value")]
    Unreviewed,
}

fn describe(error: PathError) -> &'static str {
    match error {
        PathError::InvalidRoot => "must list existing absolute folders other than `/`",
        PathError::InvalidComponent => "must be a path without `..`, and not empty or `-`",
        PathError::ExecutableInsideRoot => "the program is inside an allowed root",
        PathError::OutsideRoot | PathError::Missing | PathError::Unresolvable => {
            "does not exist inside the allowed roots"
        }
        PathError::WrongKind => "is the wrong kind; check whether a file or a folder is expected",
    }
}

#[derive(Debug)]
pub struct CheckedFile {
    pub profiles: Vec<ReviewedProfile>,
    pub sandbox: Option<(AllowedRoots, ConfinedCwd)>,
}

#[derive(Debug)]
pub(super) enum ArgValue {
    Choice(Choice),
    Path(ConfinedPath),
    Number(i64),
    Literal(String),
}

pub(super) struct Paths<'a, F> {
    pub roots: &'a AllowedRoots,
    pub cwd: &'a ConfinedCwd,
    pub facts: &'a F,
}

impl<F: PathFacts> Paths<'_, F> {
    pub fn confine(&self, raw: &Path, usage: PathUse) -> Result<ArgValue, ValueError> {
        parse_path(self.roots, self.cwd, raw, usage, self.facts)
            .map(ArgValue::Path)
            .map_err(ValueError::Path)
    }

    pub fn fixed(&self, value: &FileValue) -> Result<ArgValue, ValueError> {
        match value {
            FileValue::Choice(choice) => Ok(ArgValue::Choice(choice.clone())),
            FileValue::Number(number) => Ok(ArgValue::Number(*number)),
            FileValue::Literal(text) => literal(text),
            FileValue::File(path) => self.confine(path, PathUse::ExistingFile),
            FileValue::Directory(path) => self.confine(path, PathUse::ExistingDirectory),
            FileValue::Free(_) | FileValue::Path(_) => Err(ValueError::Unreviewed),
        }
    }

    fn default(&self, spec: &ValueSpec) -> Result<(), ValueError> {
        let usage = match spec.kind() {
            ValueKind::File => PathUse::ExistingFile,
            ValueKind::Directory => PathUse::ExistingDirectory,
            _ => return Ok(()),
        };
        match spec.default() {
            Some(DefaultValue::Literal(text)) => self.confine(Path::new(text), usage).map(|_| ()),
            _ => Ok(()),
        }
    }

    fn errors(&self, profile: &ReviewedProfile) -> Vec<ProfileError> {
        let command = profile.command();
        let fixed = command
            .fixed
            .iter()
            .enumerate()
            .filter_map(|(index, (_, value))| {
                let error = self.fixed(value.as_ref()?).err()?;
                Some((format!("fixed[{index}].value"), error))
            });
        let defaults = command
            .flags
            .iter()
            .enumerate()
            .filter_map(|(index, flag)| {
                let error = self.default(flag.value.as_ref()?).err()?;
                Some((format!("flags[{index}].value.default"), error))
            });
        fixed
            .chain(defaults)
            .map(|(field, error)| ProfileError {
                field: format!("{}.{field}", command_field(profile.path())),
                reason: error.into(),
            })
            .collect()
    }
}

pub(super) fn literal(text: &str) -> Result<ArgValue, ValueError> {
    if text.contains('\0') {
        return Err(ValueError::Nul);
    }
    Ok(ArgValue::Literal(text.to_string()))
}

fn resolve(
    sandbox: &Sandbox,
    facts: &impl PathFacts,
) -> Result<(AllowedRoots, ConfinedCwd), ProfileError> {
    let refuse = |field: &str, error| ProfileError {
        field: format!("sandbox.{field}"),
        reason: ValueError::Path(error).into(),
    };
    let roots = parse_roots(sandbox.allowed_roots.as_slice(), facts)
        .map_err(|error| refuse("allowed_roots", error))?;
    let cwd = parse_cwd(&roots, &sandbox.cwd, facts).map_err(|error| refuse("cwd", error))?;
    Ok((roots, cwd))
}

pub fn check_file(file: &CliFile, facts: &impl PathFacts) -> Result<CheckedFile, ProfileErrors> {
    let sandbox = file
        .sandbox()
        .map(|sandbox| resolve(sandbox, facts))
        .transpose();
    let (profiles, sandbox) = match (review_file(file), sandbox) {
        (Ok(profiles), Ok(sandbox)) => (profiles, sandbox),
        (reviewed, sandbox) => {
            let review_errors = reviewed.err().map(|errors| errors.0).unwrap_or_default();
            return Err(ProfileErrors(
                sandbox.err().into_iter().chain(review_errors).collect(),
            ));
        }
    };
    if let Some((roots, cwd)) = &sandbox {
        let paths = Paths { roots, cwd, facts };
        let errors: Vec<ProfileError> = profiles
            .iter()
            .flat_map(|profile| paths.errors(profile))
            .collect();
        if !errors.is_empty() {
            return Err(ProfileErrors(errors));
        }
    }
    Ok(CheckedFile { profiles, sandbox })
}
