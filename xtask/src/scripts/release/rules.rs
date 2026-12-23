use semver::Version;
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Bump {
    Patch,
    Minor,
    Major,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    pub sha: String,
    pub subject: String,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CiState {
    Passed,
    Missing,
    Pending(String),
    NotSuccessful(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseRequest {
    pub last: Version,
    pub minimum: Version,
    pub target: Version,
    pub crate_version: Version,
    pub lock_version: Version,
    pub ci: CiState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReleaseProblem {
    InvalidTag(String),
    NotAboveLastRelease {
        target: Version,
        last: Version,
    },
    BelowMinimum {
        target: Version,
        minimum: Version,
    },
    LockDisagrees {
        krate: Version,
        lock: Version,
    },
    CrateDisagrees {
        krate: Version,
        expected: Vec<Version>,
    },
    Ci(CiState),
}

impl fmt::Display for ReleaseProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidTag(tag) => write!(f, "tag {tag} is not v<major>.<minor>.<patch>"),
            Self::NotAboveLastRelease { target, last } => {
                write!(f, "{target} is not above the last release {last}")
            }
            Self::BelowMinimum { target, minimum } => write!(
                f,
                "{target} is below {minimum}, the minimum the commits require"
            ),
            Self::LockDisagrees { krate, lock } => write!(
                f,
                "Cargo.lock has mcptools {lock} but crates/mcptools/Cargo.toml has {krate}"
            ),
            Self::CrateDisagrees { krate, expected } => {
                let expected: Vec<String> = expected.iter().map(Version::to_string).collect();
                write!(
                    f,
                    "crates/mcptools/Cargo.toml has {krate}, expected {}",
                    expected.join(" or ")
                )
            }
            Self::Ci(CiState::Passed) => write!(f, "CI passed"),
            Self::Ci(CiState::Missing) => {
                write!(f, "no CI run on main for this commit; push it and wait")
            }
            Self::Ci(CiState::Pending(status)) => {
                write!(f, "CI has not completed for this commit: {status}")
            }
            Self::Ci(CiState::NotSuccessful(conclusion)) => {
                write!(f, "CI did not succeed for this commit: {conclusion}")
            }
        }
    }
}

fn breaking_footers(body: &str) -> impl Iterator<Item = &str> {
    body.lines().filter(|line| {
        line.starts_with("BREAKING CHANGE: ") || line.starts_with("BREAKING-CHANGE: ")
    })
}

fn conventional_type(subject: &str) -> Option<(&str, bool)> {
    let (prefix, _) = subject.split_once(':')?;
    let (prefix, breaking) = match prefix.strip_suffix('!') {
        Some(rest) => (rest, true),
        None => (prefix, false),
    };
    let kind = match prefix.split_once('(') {
        Some((kind, scope)) if scope.ends_with(')') => kind,
        Some(_) => return None,
        None => prefix,
    };
    let is_word = !kind.is_empty() && kind.bytes().all(|byte| byte.is_ascii_alphabetic());
    is_word.then_some((kind, breaking))
}

pub fn commit_bump(commit: &Commit) -> Bump {
    let kind = conventional_type(&commit.subject);
    if kind.is_some_and(|(_, breaking)| breaking) || breaking_footers(&commit.body).next().is_some()
    {
        Bump::Major
    } else if kind.is_some_and(|(kind, _)| kind.eq_ignore_ascii_case("feat")) {
        Bump::Minor
    } else {
        Bump::Patch
    }
}

pub fn required_bump(commits: &[Commit]) -> Bump {
    commits.iter().map(commit_bump).max().unwrap_or(Bump::Patch)
}

pub fn next_version(last: &Version, bump: Bump) -> Version {
    match bump {
        Bump::Major => Version::new(last.major + 1, 0, 0),
        Bump::Minor => Version::new(last.major, last.minor + 1, 0),
        Bump::Patch => Version::new(last.major, last.minor, last.patch + 1),
    }
}

fn lock_problem(krate: &Version, lock: &Version) -> Option<ReleaseProblem> {
    (krate != lock).then(|| ReleaseProblem::LockDisagrees {
        krate: krate.clone(),
        lock: lock.clone(),
    })
}

fn crate_problem(krate: &Version, expected: &[&Version]) -> Option<ReleaseProblem> {
    (!expected.contains(&krate)).then(|| ReleaseProblem::CrateDisagrees {
        krate: krate.clone(),
        expected: expected.iter().copied().cloned().collect(),
    })
}

fn version_problem(req: &ReleaseRequest) -> Option<ReleaseProblem> {
    if req.target <= req.last {
        Some(ReleaseProblem::NotAboveLastRelease {
            target: req.target.clone(),
            last: req.last.clone(),
        })
    } else if req.target < req.minimum {
        Some(ReleaseProblem::BelowMinimum {
            target: req.target.clone(),
            minimum: req.minimum.clone(),
        })
    } else {
        None
    }
}

fn result_of(
    problems: impl IntoIterator<Item = Option<ReleaseProblem>>,
) -> Result<(), Vec<ReleaseProblem>> {
    let problems: Vec<ReleaseProblem> = problems.into_iter().flatten().collect();
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems)
    }
}

pub fn check_release(req: &ReleaseRequest) -> Result<(), Vec<ReleaseProblem>> {
    result_of([
        version_problem(req),
        lock_problem(&req.crate_version, &req.lock_version),
        crate_problem(&req.crate_version, &[&req.last, &req.target]),
        (req.ci != CiState::Passed).then(|| ReleaseProblem::Ci(req.ci.clone())),
    ])
}

pub fn check_tag(tag: &str, krate: &Version, lock: &Version) -> Result<(), Vec<ReleaseProblem>> {
    let tag_problem = match parse_tag(tag) {
        Some(version) => crate_problem(krate, &[&version]),
        None => Some(ReleaseProblem::InvalidTag(tag.to_string())),
    };
    result_of([tag_problem, lock_problem(krate, lock)])
}

pub const LOG_FORMAT: &str = "--format=%H%x1f%s%x1f%b%x1e";

pub fn parse_commits(log: &str) -> Vec<Commit> {
    log.split('\u{1e}')
        .filter_map(|record| {
            let mut fields = record.trim_start().splitn(3, '\u{1f}');
            Some(Commit {
                sha: fields.next().filter(|sha| !sha.is_empty())?.to_string(),
                subject: fields.next()?.to_string(),
                body: fields.next()?.trim_end().to_string(),
            })
        })
        .collect()
}

pub fn parse_tag(tag: &str) -> Option<Version> {
    Version::parse(tag.strip_prefix('v')?).ok()
}

pub fn last_release<'a>(tags: impl IntoIterator<Item = &'a str>) -> Option<Version> {
    tags.into_iter().filter_map(parse_tag).max()
}

pub fn remote_tags(ls_remote: &str) -> impl Iterator<Item = &str> {
    ls_remote
        .lines()
        .filter_map(|line| line.split_once("refs/tags/").map(|(_, tag)| tag))
}

pub fn manifest_version(manifest: &str) -> Option<Version> {
    let line = manifest
        .lines()
        .find_map(|line| line.strip_prefix("version = \""))?;
    Version::parse(line.split('"').next()?).ok()
}

pub fn lock_version(lock: &str, package: &str) -> Option<Version> {
    let name = format!("name = \"{package}\"");
    lock.split("[[package]]")
        .find(|entry| entry.lines().any(|line| line == name))
        .and_then(manifest_version)
}

pub fn ci_state(runs_json: &str) -> CiState {
    let Ok(runs) = serde_json::from_str::<Vec<serde_json::Value>>(runs_json) else {
        return CiState::NotSuccessful("unreadable gh output".into());
    };
    let Some(run) = runs.first() else {
        return CiState::Missing;
    };
    let field = |name: &str| run[name].as_str().filter(|text| !text.is_empty());
    match (field("status"), field("conclusion")) {
        (Some("completed"), Some("success")) => CiState::Passed,
        (Some("completed"), conclusion) => {
            CiState::NotSuccessful(conclusion.unwrap_or("unknown").into())
        }
        (status, _) => CiState::Pending(status.unwrap_or("unknown").into()),
    }
}

const CAUSES_SHOWN: usize = 20;

pub fn render_plan(commits: &[Commit], req: &ReleaseRequest) -> String {
    let bump = required_bump(commits);
    let count = |wanted| {
        commits
            .iter()
            .filter(|commit| commit_bump(commit) == wanted)
            .count()
    };
    let mut lines = vec![
        format!("Last release:  v{}", req.last),
        format!(
            "Commits since: {} ({} major, {} minor, {} patch)",
            commits.len(),
            count(Bump::Major),
            count(Bump::Minor),
            count(Bump::Patch)
        ),
        format!("Required bump: {}", format!("{bump:?}").to_lowercase()),
        "Caused by:".to_string(),
    ];
    for commit in commits
        .iter()
        .filter(|commit| commit_bump(commit) == bump)
        .take(CAUSES_SHOWN)
    {
        let sha: String = commit.sha.chars().take(7).collect();
        lines.push(format!("  {sha} {}", commit.subject));
        lines.extend(breaking_footers(&commit.body).map(|footer| format!("    {footer}")));
    }
    if count(bump) > CAUSES_SHOWN {
        lines.push(format!("  and {} more", count(bump) - CAUSES_SHOWN));
    }
    lines.push(format!("Minimum:       {}", req.minimum));
    lines.push(format!("Next version:  {}", req.target));
    match check_release(req) {
        Ok(()) => lines.push("Problems:      none".to_string()),
        Err(problems) => {
            lines.push("Problems:".to_string());
            lines.extend(problems.iter().map(|problem| format!("  - {problem}")));
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    fn commit(subject: &str, body: &str) -> Commit {
        Commit {
            sha: "abc1234def".into(),
            subject: subject.into(),
            body: body.into(),
        }
    }

    fn request(target: &str) -> ReleaseRequest {
        ReleaseRequest {
            last: v("1.11.0"),
            minimum: v("2.0.0"),
            target: v(target),
            crate_version: v("1.11.0"),
            lock_version: v("1.11.0"),
            ci: CiState::Passed,
        }
    }

    #[test]
    fn commit_bumps() {
        for (subject, body, bump) in [
            ("feat!: drop x", "", Bump::Major),
            ("feat(cli)!: drop x", "", Bump::Major),
            ("chore!: drop x", "", Bump::Major),
            ("fix: x", "text\n\nBREAKING CHANGE: gone", Bump::Major),
            ("fix: x", "BREAKING-CHANGE: gone", Bump::Major),
            ("Untyped", "BREAKING CHANGE: gone", Bump::Major),
            ("feat: x", "", Bump::Minor),
            ("feat(cli): x", "", Bump::Minor),
            ("Feat: x", "", Bump::Minor),
            ("fix: x", "", Bump::Patch),
            ("fix: x", "no BREAKING CHANGE: here", Bump::Patch),
            ("fix: x", "breaking change: lower case", Bump::Patch),
            ("feature: x", "", Bump::Patch),
            ("feat without a colon", "", Bump::Patch),
            ("Add the thing!: now", "", Bump::Patch),
            ("", "", Bump::Patch),
        ] {
            assert_eq!(
                commit_bump(&commit(subject, body)),
                bump,
                "{subject}|{body}"
            );
        }
    }

    #[test]
    fn required_bump_is_the_largest() {
        let patch = commit("fix: a", "");
        let minor = commit("feat: b", "");
        let major = commit("refactor!: c", "");
        assert_eq!(required_bump(&[]), Bump::Patch);
        assert_eq!(required_bump(&[patch.clone(), minor.clone()]), Bump::Minor);
        assert_eq!(required_bump(&[major, minor, patch]), Bump::Major);
    }

    #[test]
    fn next_version_resets_lower_parts() {
        let last = v("1.11.3");
        assert_eq!(next_version(&last, Bump::Patch), v("1.11.4"));
        assert_eq!(next_version(&last, Bump::Minor), v("1.12.0"));
        assert_eq!(next_version(&last, Bump::Major), v("2.0.0"));
    }

    #[test]
    fn minimum_and_higher_targets_are_accepted() {
        for target in ["2.0.0", "2.1.0", "3.0.0"] {
            assert_eq!(check_release(&request(target)), Ok(()), "{target}");
        }
    }

    #[test]
    fn low_targets_are_refused() {
        for target in ["1.12.0", "2.0.0-beta.1"] {
            assert_eq!(
                check_release(&request(target)),
                Err(vec![ReleaseProblem::BelowMinimum {
                    target: v(target),
                    minimum: v("2.0.0"),
                }])
            );
        }
        for target in ["1.11.0", "1.10.0"] {
            assert_eq!(
                check_release(&request(target)),
                Err(vec![ReleaseProblem::NotAboveLastRelease {
                    target: v(target),
                    last: v("1.11.0"),
                }])
            );
        }
    }

    #[test]
    fn anything_but_passed_ci_is_refused() {
        for ci in [
            CiState::Missing,
            CiState::Pending("queued".into()),
            CiState::NotSuccessful("skipped".into()),
        ] {
            let mut req = request("2.0.0");
            req.ci = ci.clone();
            assert_eq!(check_release(&req), Err(vec![ReleaseProblem::Ci(ci)]));
        }
    }

    #[test]
    fn crate_and_lock_versions_must_agree() {
        let mut req = request("2.0.0");
        req.lock_version = v("1.10.0");
        assert_eq!(
            check_release(&req),
            Err(vec![ReleaseProblem::LockDisagrees {
                krate: v("1.11.0"),
                lock: v("1.10.0"),
            }])
        );
        req.crate_version = v("1.12.0");
        req.lock_version = v("1.12.0");
        assert_eq!(
            check_release(&req),
            Err(vec![ReleaseProblem::CrateDisagrees {
                krate: v("1.12.0"),
                expected: vec![v("1.11.0"), v("2.0.0")],
            }])
        );
        req.crate_version = v("2.0.0");
        req.lock_version = v("2.0.0");
        assert_eq!(check_release(&req), Ok(()));
    }

    #[test]
    fn every_problem_is_reported_at_once() {
        let mut req = request("1.12.0");
        req.lock_version = v("1.0.0");
        req.ci = CiState::Missing;
        assert_eq!(check_release(&req).unwrap_err().len(), 3);
    }

    #[test]
    fn tag_must_match_crate_and_lock() {
        assert_eq!(check_tag("v2.0.0", &v("2.0.0"), &v("2.0.0")), Ok(()));
        for (tag, krate, lock) in [
            ("v2.0.0", "1.11.0", "1.11.0"),
            ("v2.0.0", "2.0.0", "1.11.0"),
            ("2.0.0", "2.0.0", "2.0.0"),
            ("vnext", "2.0.0", "2.0.0"),
        ] {
            assert!(
                check_tag(tag, &v(krate), &v(lock)).is_err(),
                "{tag} {krate} {lock}"
            );
        }
    }

    #[test]
    fn log_records_become_commits() {
        let log = "aaa\u{1f}feat: x\u{1f}line one\nline two\n\u{1e}\nbbb\u{1f}fix: y\u{1f}\u{1e}\n";
        let commits = parse_commits(log);
        assert_eq!(commits.len(), 2);
        assert_eq!(commits[0].sha, "aaa");
        assert_eq!(commits[0].body, "line one\nline two");
        assert_eq!(commits[1].subject, "fix: y");
        assert!(parse_commits("").is_empty());
    }

    #[test]
    fn last_release_is_the_highest_version_tag() {
        assert_eq!(
            last_release(["v1.9.0", "nightly", "v1.11.0", "v1.10.0", "2.0.0"]),
            Some(v("1.11.0"))
        );
        assert_eq!(last_release(["nightly"]), None);
        assert_eq!(
            last_release(remote_tags(
                "aaa\trefs/tags/v1.11.0\nbbb\trefs/tags/v1.11.0^{}\nccc\trefs/tags/v1.9.0\n"
            )),
            Some(v("1.11.0"))
        );
    }

    #[test]
    fn versions_are_read_from_manifest_and_lock() {
        let manifest = "[package]\nname = \"mcptools\"\nversion = \"1.11.0\"\n\n[dependencies.x]\nversion = \"9.0.0\"\n";
        let lock = "version = 4\n\n[[package]]\nname = \"mcptools_core\"\nversion = \"0.0.0\"\n\n[[package]]\nname = \"mcptools\"\nversion = \"1.11.0\"\n";
        assert_eq!(manifest_version(manifest), Some(v("1.11.0")));
        assert_eq!(manifest_version("[workspace]\n"), None);
        assert_eq!(lock_version(lock, "mcptools"), Some(v("1.11.0")));
        assert_eq!(lock_version(lock, "absent"), None);
    }

    #[test]
    fn only_a_completed_successful_run_passes() {
        for (json, state) in [
            (
                r#"[{"status":"completed","conclusion":"success"}]"#,
                CiState::Passed,
            ),
            ("[]", CiState::Missing),
            (
                r#"[{"status":"in_progress","conclusion":""}]"#,
                CiState::Pending("in_progress".into()),
            ),
            (
                r#"[{"status":"completed","conclusion":"failure"}]"#,
                CiState::NotSuccessful("failure".into()),
            ),
            (
                r#"[{"status":"completed","conclusion":"skipped"}]"#,
                CiState::NotSuccessful("skipped".into()),
            ),
            (
                r#"[{"status":"completed","conclusion":null}]"#,
                CiState::NotSuccessful("unknown".into()),
            ),
            (r#"[{}]"#, CiState::Pending("unknown".into())),
            (
                "not json",
                CiState::NotSuccessful("unreadable gh output".into()),
            ),
        ] {
            assert_eq!(ci_state(json), state, "{json}");
        }
    }

    #[test]
    fn plan_names_the_cause_and_the_problems() {
        let commits = [
            commit("feat: add y", ""),
            commit(
                "fix: z",
                "why\n\nBREAKING CHANGE: strand is gone\nsince 3c644dc\n\nRefs: X",
            ),
        ];
        let mut req = request("2.0.0");
        req.ci = CiState::Missing;
        let plan = render_plan(&commits, &req);
        for expected in [
            "Last release:  v1.11.0",
            "Commits since: 2 (1 major, 1 minor, 0 patch)",
            "Required bump: major",
            "abc1234 fix: z",
            "BREAKING CHANGE: strand is gone",
            "Next version:  2.0.0",
            "no CI run",
        ] {
            assert!(plan.contains(expected), "{expected}\n{plan}");
        }
        assert!(!plan.contains("add y"), "{plan}");
    }
}
