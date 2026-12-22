use std::path::{Path, PathBuf};

use mcptools_core::confine::{
    check_executable, parse_cwd, parse_path, parse_roots, FileType, PathError, PathFacts, PathUse,
};

struct Facts;
impl PathFacts for Facts {
    fn canonicalize(&self, path: &Path) -> Result<PathBuf, PathError> {
        let Some(path) = path.to_str() else {
            return Ok(path.into());
        };
        match path {
            "/loop" | "/srv/project/loop" => Err(PathError::Unresolvable),
            "/missing" | "/srv/project/missing" => Err(PathError::Missing),
            "/usr/bin/link" => Ok(PathBuf::from("/srv/project/file")),
            "/srv/project/nested/file" => Ok(PathBuf::from("/srv/project/nested/file")),
            "/root-link" => Ok(PathBuf::from("/")),
            "/srv/project/." => Ok(PathBuf::from("/srv/project")),
            "/srv/project/inside-link" => Ok(PathBuf::from("/srv/project/file")),
            "/srv/project/outside-link" => Ok(PathBuf::from("/outside/file")),
            "/srv/project/nested-link" => Ok(PathBuf::from("/srv/project/nested")),
            "/srv/project/cwd-link" => Ok(PathBuf::from("/outside")),
            "/tmp/project" => Ok(PathBuf::from("/private/tmp/project")),
            "/tmp/project/file" => Ok(PathBuf::from("/private/tmp/project/file")),
            _ => Ok(path.into()),
        }
    }
    fn file_type(&self, path: &Path) -> Result<FileType, PathError> {
        let Some(path) = path.to_str() else {
            return Ok(FileType::File);
        };
        match path {
            "/srv/project/nested/file"
            | "/srv/project/file"
            | "/srv/project/-file"
            | "/srv/media/file"
            | "/srv/project2/file"
            | "/outside/file"
            | "/private/tmp/project/file"
            | "/usr/bin/tool" => Ok(FileType::File),
            "/srv/project/special" | "/usr/bin/special" => Ok(FileType::Special),
            _ => Ok(FileType::Directory),
        }
    }
}

struct CanonicalOutput<'a>(&'a str);

impl PathFacts for CanonicalOutput<'_> {
    fn canonicalize(&self, _: &Path) -> Result<PathBuf, PathError> {
        Ok(self.0.into())
    }

    fn file_type(&self, _: &Path) -> Result<FileType, PathError> {
        Ok(FileType::File)
    }
}

fn roots() -> mcptools_core::confine::AllowedRoots {
    parse_roots(&["/srv/project".into(), "/srv/media".into()], &Facts).expect("valid roots")
}

fn cwd() -> mcptools_core::confine::ConfinedCwd {
    parse_cwd(&roots(), Path::new("/srv/project"), &Facts).expect("valid cwd")
}

#[test]
fn valid_cwds() {
    for path in ["/srv/project", "/srv/project/nested"] {
        assert_eq!(
            parse_cwd(&roots(), Path::new(path), &Facts)
                .expect("valid cwd")
                .as_path(),
            Path::new(path)
        );
    }
    let linked = parse_cwd(&roots(), Path::new("/srv/project/nested-link"), &Facts)
        .expect("valid linked cwd");
    assert_eq!(linked.as_path(), Path::new("/srv/project/nested"));
}

#[test]
fn invalid_roots() {
    for paths in [
        vec![],
        vec![PathBuf::from("relative")],
        vec![PathBuf::from("/")],
        vec![PathBuf::from("/root-link")],
        vec![PathBuf::from("/srv/project/file")],
        vec![PathBuf::from("/missing")],
        vec![PathBuf::from("/srv/project/../project")],
        vec![PathBuf::from("/srv/project"), PathBuf::from("/missing")],
    ] {
        assert_eq!(
            parse_roots(&paths, &Facts).unwrap_err(),
            PathError::InvalidRoot
        );
    }
}

#[test]
fn invalid_cwds() {
    for (path, error) in [
        ("relative", PathError::InvalidComponent),
        ("/srv/project/../project", PathError::InvalidComponent),
        ("/missing", PathError::Missing),
        ("/srv/project/file", PathError::WrongKind),
        ("/srv/project/special", PathError::WrongKind),
        ("/srv/project/loop", PathError::Unresolvable),
        ("/outside", PathError::OutsideRoot),
        ("/srv/project/cwd-link", PathError::OutsideRoot),
    ] {
        assert_eq!(
            parse_cwd(&roots(), Path::new(path), &Facts).unwrap_err(),
            error
        );
    }
}

#[test]
fn valid_inputs() {
    for (raw, expected) in [
        ("file", "/srv/project/file"),
        ("/srv/project/file", "/srv/project/file"),
        ("/srv/media/file", "/srv/media/file"),
        ("inside-link", "/srv/project/file"),
        ("-file", "/srv/project/-file"),
        (".", "/srv/project"),
        ("nested", "/srv/project/nested"),
    ] {
        let usage = match raw {
            "." | "nested" => PathUse::ExistingDirectory,
            _ => PathUse::ExistingFile,
        };
        assert_eq!(
            parse_path(&roots(), &cwd(), Path::new(raw), usage, &Facts)
                .expect("valid input")
                .as_path()
                .as_os_str(),
            Path::new(expected).as_os_str()
        );
    }
}

#[cfg(unix)]
#[test]
fn non_utf8_input() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let raw = Path::new(OsStr::from_bytes(b"file\xff"));
    let expected = Path::new(OsStr::from_bytes(b"/srv/project/file\xff"));
    assert_eq!(
        parse_path(&roots(), &cwd(), raw, PathUse::ExistingFile, &Facts)
            .expect("valid non-UTF-8 input")
            .as_path()
            .as_os_str(),
        expected.as_os_str()
    );
}

#[test]
fn tmp_aliases_work_both_ways() {
    for (root, input) in [
        ("/tmp/project", "/private/tmp/project/file"),
        ("/private/tmp/project", "/tmp/project/file"),
    ] {
        let roots = parse_roots(&[root.into()], &Facts).expect("valid roots");
        let cwd = parse_cwd(&roots, Path::new(root), &Facts).expect("valid cwd");
        assert_eq!(cwd.as_path(), Path::new("/private/tmp/project"));
        assert_eq!(
            parse_path(
                &roots,
                &cwd,
                Path::new(input),
                PathUse::ExistingFile,
                &Facts
            )
            .expect("valid input")
            .as_path(),
            Path::new("/private/tmp/project/file")
        );
    }
}

#[test]
fn nested_cwd_resolves_relative_input() {
    let roots = roots();
    let cwd = parse_cwd(&roots, Path::new("/srv/project/nested"), &Facts).expect("valid cwd");
    assert_eq!(cwd.as_path(), Path::new("/srv/project/nested"));
    assert_eq!(
        parse_path(
            &roots,
            &cwd,
            Path::new("file"),
            PathUse::ExistingFile,
            &Facts
        )
        .expect("valid input")
        .as_path(),
        Path::new("/srv/project/nested/file")
    );
}

#[test]
fn invalid_inputs() {
    for (raw, usage, error) in [
        ("..", PathUse::ExistingFile, PathError::InvalidComponent),
        ("../x", PathUse::ExistingFile, PathError::InvalidComponent),
        ("a/../x", PathUse::ExistingFile, PathError::InvalidComponent),
        ("", PathUse::ExistingFile, PathError::InvalidComponent),
        (
            "bad\0name",
            PathUse::ExistingFile,
            PathError::InvalidComponent,
        ),
        ("-", PathUse::ExistingFile, PathError::InvalidComponent),
        ("/", PathUse::ExistingDirectory, PathError::OutsideRoot),
        (
            "/srv/project2/file",
            PathUse::ExistingFile,
            PathError::OutsideRoot,
        ),
        (
            "/outside/file",
            PathUse::ExistingFile,
            PathError::OutsideRoot,
        ),
        (
            "outside-link",
            PathUse::ExistingFile,
            PathError::OutsideRoot,
        ),
        ("missing", PathUse::ExistingFile, PathError::Missing),
        ("loop", PathUse::ExistingFile, PathError::Unresolvable),
        ("file", PathUse::ExistingDirectory, PathError::WrongKind),
        ("nested", PathUse::ExistingFile, PathError::WrongKind),
        ("special", PathUse::ExistingFile, PathError::WrongKind),
    ] {
        assert_eq!(
            parse_path(&roots(), &cwd(), Path::new(raw), usage, &Facts).unwrap_err(),
            error,
            "{raw:?}"
        );
    }
}

#[test]
fn executable_must_resolve_outside_roots() {
    assert_eq!(
        check_executable(&roots(), Path::new("/usr/bin/tool"), &Facts).expect("outside executable"),
        Path::new("/usr/bin/tool")
    );
    assert_eq!(
        check_executable(&roots(), Path::new("/usr/bin/link"), &Facts).unwrap_err(),
        PathError::ExecutableInsideRoot
    );
}

#[test]
fn executable_rejects_directory() {
    assert_eq!(
        check_executable(&roots(), Path::new("/usr/bin"), &Facts),
        Err(PathError::WrongKind)
    );
}

#[test]
fn executable_rejects_special_file() {
    assert_eq!(
        check_executable(&roots(), Path::new("/usr/bin/special"), &Facts),
        Err(PathError::WrongKind)
    );
}

#[test]
fn executable_reports_missing_path() {
    assert_eq!(
        check_executable(&roots(), Path::new("/missing"), &Facts),
        Err(PathError::Missing)
    );
}

#[test]
fn executable_reports_symlink_loop() {
    assert_eq!(
        check_executable(&roots(), Path::new("/loop"), &Facts),
        Err(PathError::Unresolvable)
    );
}

#[test]
fn executable_rejects_relative_path() {
    assert_eq!(
        check_executable(&roots(), Path::new("usr/bin/tool"), &Facts),
        Err(PathError::InvalidComponent)
    );
}

#[test]
fn executable_rejects_parent_component() {
    assert_eq!(
        check_executable(&roots(), Path::new("/usr/bin/../tool"), &Facts),
        Err(PathError::InvalidComponent)
    );
}

#[test]
fn executable_rejects_file_inside_root() {
    assert_eq!(
        check_executable(&roots(), Path::new("/srv/project/file"), &Facts),
        Err(PathError::ExecutableInsideRoot)
    );
}

#[test]
fn executable_accepts_file_in_sibling_directory() {
    let path = Path::new("/srv/project2/file");
    assert_eq!(
        check_executable(&roots(), path, &Facts),
        Ok(path.to_path_buf())
    );
}

#[test]
fn rejects_invalid_canonical_output() {
    for canonical in ["relative", "/usr/bin/../tool", "", "/usr/bin/bad\0name"] {
        assert_eq!(
            check_executable(
                &roots(),
                Path::new("/usr/bin/tool"),
                &CanonicalOutput(canonical)
            ),
            Err(PathError::Unresolvable),
            "{canonical:?}"
        );
    }
}

#[test]
fn rejects_untidy_canonical_output() {
    for canonical in ["/srv/project/.", "//", "/usr//bin/tool", "/usr/bin/tool/"] {
        assert_eq!(
            check_executable(
                &roots(),
                Path::new("/usr/bin/tool"),
                &CanonicalOutput(canonical)
            ),
            Err(PathError::Unresolvable),
            "{canonical:?}"
        );
    }
}
