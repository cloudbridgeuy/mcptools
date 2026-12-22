use std::path::{Component, Path, PathBuf};

#[derive(Debug)]
pub struct AllowedRoots(Vec<PathBuf>);

#[derive(Debug)]
pub struct ConfinedPath(PathBuf);

#[derive(Debug)]
pub struct ConfinedCwd(ConfinedPath);

impl ConfinedPath {
    pub fn as_path(&self) -> &Path {
        &self.0
    }
}

impl ConfinedCwd {
    pub fn as_path(&self) -> &Path {
        self.0.as_path()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileType {
    File,
    Directory,
    Special,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathUse {
    ExistingFile,
    ExistingDirectory,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathError {
    InvalidRoot,
    InvalidComponent,
    ExecutableInsideRoot,
    OutsideRoot,
    Missing,
    WrongKind,
    Unresolvable,
}

/// Map `NotFound` to `PathError::Missing` and all other I/O errors to
/// `PathError::Unresolvable`.
pub trait PathFacts {
    /// Resolve paths through the OS with `std::fs::canonicalize`, following symlinks and
    /// returning the on-disk letter case. Wrong case can bypass executable exclusion on
    /// case-insensitive disks.
    fn canonicalize(&self, path: &Path) -> Result<PathBuf, PathError>;

    /// Return `FileType::Special` for anything other than regular files and directories.
    fn file_type(&self, canonical: &Path) -> Result<FileType, PathError>;
}

fn valid(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && !path.as_os_str().as_encoded_bytes().contains(&0)
        && !path
            .components()
            .any(|part| matches!(part, Component::ParentDir | Component::Prefix(_)))
}

fn resolve(path: &Path, facts: &impl PathFacts) -> Result<PathBuf, PathError> {
    if !path.is_absolute() || !valid(path) {
        return Err(PathError::InvalidComponent);
    }
    let canonical = facts.canonicalize(path)?;
    if !canonical.is_absolute() || !valid(&canonical) {
        return Err(PathError::Unresolvable);
    }
    if canonical.as_os_str() != canonical.components().collect::<PathBuf>().as_os_str() {
        return Err(PathError::Unresolvable);
    }
    Ok(canonical)
}

fn inside(roots: &AllowedRoots, path: &Path) -> bool {
    roots.0.iter().any(|root| path.starts_with(root))
}

pub fn parse_roots(
    configured: &[PathBuf],
    facts: &impl PathFacts,
) -> Result<AllowedRoots, PathError> {
    if configured.is_empty() {
        return Err(PathError::InvalidRoot);
    }
    let roots = configured
        .iter()
        .map(|root| {
            let canonical = resolve(root, facts).map_err(|_| PathError::InvalidRoot)?;
            if canonical.parent().is_none()
                || facts.file_type(&canonical) != Ok(FileType::Directory)
            {
                return Err(PathError::InvalidRoot);
            }
            Ok(canonical)
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(AllowedRoots(roots))
}

pub fn parse_cwd(
    roots: &AllowedRoots,
    configured: &Path,
    facts: &impl PathFacts,
) -> Result<ConfinedCwd, PathError> {
    confined_path(roots, configured, FileType::Directory, facts).map(ConfinedCwd)
}

pub fn check_executable(
    roots: &AllowedRoots,
    executable: &Path,
    facts: &impl PathFacts,
) -> Result<PathBuf, PathError> {
    let canonical = resolve(executable, facts)?;
    if inside(roots, &canonical) {
        return Err(PathError::ExecutableInsideRoot);
    }
    if facts.file_type(&canonical)? != FileType::File {
        return Err(PathError::WrongKind);
    }
    Ok(canonical)
}

pub fn parse_path(
    roots: &AllowedRoots,
    cwd: &ConfinedCwd,
    raw: &Path,
    usage: PathUse,
    facts: &impl PathFacts,
) -> Result<ConfinedPath, PathError> {
    if !valid(raw) || raw == Path::new("-") {
        return Err(PathError::InvalidComponent);
    }
    let expected = match usage {
        PathUse::ExistingFile => FileType::File,
        PathUse::ExistingDirectory => FileType::Directory,
    };
    confined_path(roots, &cwd.as_path().join(raw), expected, facts)
}

fn confined_path(
    roots: &AllowedRoots,
    candidate: &Path,
    expected: FileType,
    facts: &impl PathFacts,
) -> Result<ConfinedPath, PathError> {
    let canonical = resolve(candidate, facts)?;
    if !inside(roots, &canonical) {
        return Err(PathError::OutsideRoot);
    }
    if facts.file_type(&canonical)? != expected {
        return Err(PathError::WrongKind);
    }
    Ok(ConfinedPath(canonical))
}
