pub mod rules;

use crate::cli::{ReleaseAction, ReleaseArgs};
use color_eyre::eyre::{bail, eyre, Context, Result};
use duct::cmd;
use rules::{CiState, ReleaseProblem, ReleaseRequest};
use semver::Version;
use std::path::PathBuf;

const GITHUB_REPO: &str = "cloudbridgeuy/mcptools";
const PACKAGE: &str = "mcptools";

pub fn run(args: &ReleaseArgs) -> Result<()> {
    match &args.action {
        ReleaseAction::Plan { version } => plan(version.as_ref()),
        ReleaseAction::VerifyTag { tag } => verify_tag(tag),
    }
}

fn plan(requested: Option<&Version>) -> Result<()> {
    let local_tags = cmd!("git", "tag", "--list").read()?;
    let remote_tags = cmd!("git", "ls-remote", "--tags", "origin")
        .read()
        .context("Cannot list the tags on origin")?;
    let last = rules::last_release(local_tags.lines().chain(rules::remote_tags(&remote_tags)))
        .ok_or_else(|| eyre!("No v<major>.<minor>.<patch> tag found"))?;
    let log = cmd!("git", "log", rules::LOG_FORMAT, format!("v{last}..HEAD"))
        .read()
        .with_context(|| format!("Cannot read commits since v{last}; run git fetch --tags"))?;
    let commits = rules::parse_commits(&log);
    let minimum = rules::next_version(&last, rules::required_bump(&commits));
    let (crate_version, lock_version) = recorded_versions()?;
    let request = ReleaseRequest {
        target: requested.unwrap_or(&minimum).clone(),
        last,
        minimum,
        crate_version,
        lock_version,
        ci: head_ci_state()?,
    };
    eprintln!("{}", rules::render_plan(&commits, &request));
    refuse_on_problems(rules::check_release(&request))?;
    println!("{}", request.target);
    Ok(())
}

fn verify_tag(tag: &str) -> Result<()> {
    let (crate_version, lock_version) = recorded_versions()?;
    if let Err(problems) = rules::check_tag(tag, &crate_version, &lock_version) {
        for problem in &problems {
            eprintln!("  - {problem}");
        }
        refuse_on_problems(Err(problems))?;
    }
    eprintln!("{tag}, crates/mcptools/Cargo.toml and Cargo.lock agree");
    Ok(())
}

fn refuse_on_problems(result: Result<(), Vec<ReleaseProblem>>) -> Result<()> {
    if let Err(problems) = result {
        bail!("Release refused: {} problem(s)", problems.len());
    }
    Ok(())
}

fn recorded_versions() -> Result<(Version, Version)> {
    let root = PathBuf::from(cmd!("git", "rev-parse", "--show-toplevel").read()?);
    let manifest = std::fs::read_to_string(root.join("crates/mcptools/Cargo.toml"))?;
    let lock = std::fs::read_to_string(root.join("Cargo.lock"))?;
    Ok((
        rules::manifest_version(&manifest)
            .ok_or_else(|| eyre!("No version in crates/mcptools/Cargo.toml"))?,
        rules::lock_version(&lock, PACKAGE).ok_or_else(|| eyre!("No {PACKAGE} in Cargo.lock"))?,
    ))
}

fn head_ci_state() -> Result<CiState> {
    let head = cmd!("git", "rev-parse", "HEAD").read()?;
    let runs = cmd!(
        "gh",
        "run",
        "list",
        "--repo",
        GITHUB_REPO,
        "--workflow",
        "ci.yml",
        "--branch",
        "main",
        "--event",
        "push",
        "--commit",
        head,
        "--limit",
        "1",
        "--json",
        "status,conclusion"
    )
    .read()
    .context("Cannot read the CI status with gh")?;
    Ok(rules::ci_state(&runs))
}
