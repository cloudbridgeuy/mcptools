use mcptools_core::confine::{FileType, PathError, PathFacts};
use std::io::{Error, ErrorKind};
use std::path::{Path, PathBuf};

pub struct LivePathFacts;

fn path_error(error: Error) -> PathError {
    match error.kind() {
        ErrorKind::NotFound => PathError::Missing,
        _ => PathError::Unresolvable,
    }
}

impl PathFacts for LivePathFacts {
    fn canonicalize(&self, path: &Path) -> Result<PathBuf, PathError> {
        std::fs::canonicalize(path).map_err(path_error)
    }

    fn file_type(&self, canonical: &Path) -> Result<FileType, PathError> {
        let kind = std::fs::symlink_metadata(canonical)
            .map_err(path_error)?
            .file_type();
        Ok(if kind.is_file() {
            FileType::File
        } else if kind.is_dir() {
            FileType::Directory
        } else {
            FileType::Special
        })
    }
}
