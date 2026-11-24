pub mod plan;
pub mod plist;

use crate::cli::{DepsAction, DepsArgs, ScheduleArgs};
use chrono::{Local, NaiveDate};
use color_eyre::eyre::{bail, eyre, Result};
use duct::cmd;
use plan::{Bump, BumpKind, Outcome};
use std::path::{Path, PathBuf};

const MAIN_BRANCH: &str = "main";
const LINT_TAIL_LINES: usize = 60;

pub fn run(args: &DepsArgs) -> Result<()> {
    match &args.action {
        None => update(),
        Some(DepsAction::InstallSchedule(schedule)) => install_schedule(schedule),
        Some(DepsAction::UninstallSchedule) => uninstall_schedule(),
    }
}

fn home() -> Result<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| eyre!("HOME is not set"))
}

fn repo_root() -> Result<PathBuf> {
    let top = cmd!("git", "rev-parse", "--show-toplevel").read()?;
    Ok(PathBuf::from(top.trim()))
}

fn installed_chrome() -> Vec<PathBuf> {
    let stable = PathBuf::from("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome");
    if stable.exists() {
        vec![stable]
    } else {
        Vec::new()
    }
}

fn install_schedule(args: &ScheduleArgs) -> Result<()> {
    let home = home()?;
    let schedule = plist::Schedule {
        repo_root: repo_root()?,
        home: home.clone(),
        hour: args.hour,
        minute: args.minute,
        chrome: plist::resolve_chrome(
            args.chrome.clone(),
            std::env::var_os("CHROME").map(PathBuf::from),
            &installed_chrome(),
        ),
    };
    for job in plist::JOBS {
        let path = plist::plist_path(&home, job);
        let log = plist::log_path(&home, job);
        for parent in [path.parent(), log.parent()].into_iter().flatten() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, plist::render_plist(&schedule, job))?;
        println!("Wrote {}", path.display());
        println!("Logs: {}", log.display());
        println!(
            "Load with: launchctl bootstrap gui/$(id -u) {}",
            path.display()
        );
    }
    Ok(())
}

fn uninstall_schedule() -> Result<()> {
    let home = home()?;
    for job in plist::JOBS {
        let path = plist::plist_path(&home, job);
        if path.exists() {
            std::fs::remove_file(&path)?;
            println!("Removed {}", path.display());
        } else {
            println!("Not installed: {}", path.display());
        }
        println!(
            "Unload with: launchctl bootout gui/$(id -u)/{}",
            job.label()
        );
    }
    Ok(())
}

fn require_tool(subcommand: &str, crate_name: &str) -> Result<()> {
    let found = cmd!("cargo", subcommand, "--version")
        .stdout_null()
        .stderr_null()
        .unchecked()
        .run()?
        .status
        .success();
    if !found {
        bail!(plan::install_hint(crate_name));
    }
    Ok(())
}

fn capture(dir: &Path, program: &str, args: &[&str]) -> Result<String> {
    let output = duct::cmd(program, args)
        .dir(dir)
        .stderr_to_stdout()
        .unchecked()
        .read()?;
    Ok(output)
}

fn has_changes(dir: &Path) -> Result<bool> {
    Ok(!capture(dir, "git", &["status", "--porcelain"])?
        .trim()
        .is_empty())
}

fn lint(dir: &Path) -> Result<Option<String>> {
    let output = duct::cmd("cargo", ["xtask", "lint"])
        .dir(dir)
        .stderr_to_stdout()
        .unchecked()
        .stdout_capture()
        .run()?;
    if output.status.success() {
        return Ok(None);
    }
    let text = String::from_utf8_lossy(&output.stdout);
    Ok(Some(plan::tail_lines(
        &plan::strip_ansi(&text),
        LINT_TAIL_LINES,
    )))
}

fn commit(dir: &Path, kind: BumpKind, bumps: &[Bump]) -> Result<()> {
    duct::cmd("git", ["add", "-A"]).dir(dir).run()?;
    duct::cmd("git", ["commit", "-m", &plan::commit_message(kind, bumps)])
        .dir(dir)
        .run()?;
    Ok(())
}

fn write_report(
    repo_root: &Path,
    date: NaiveDate,
    outcome: &Outcome,
    outdated: &[Bump],
    vulnerabilities: &[plan::Vulnerability],
) -> Result<PathBuf> {
    let dir = repo_root.join("target").join("deps-reports");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("deps-{}.md", date.format("%Y-%m-%d")));
    std::fs::write(
        &path,
        plan::render_report(date, outcome, outdated, vulnerabilities),
    )?;
    println!("Report: {}", path.display());
    Ok(path)
}

fn update() -> Result<()> {
    require_tool("upgrade", "cargo-edit")?;
    require_tool("audit", "cargo-audit")?;

    let root = repo_root()?;
    let date = Local::now().date_naive();
    let branch = plan::branch_name(date);
    let worktree = plan::worktree_dir(&root, &branch);
    cmd!(
        "git",
        "worktree",
        "add",
        "-b",
        &branch,
        &worktree,
        MAIN_BRANCH
    )
    .dir(&root)
    .run()?;

    let outdated = plan::parse_upgrade_table(&capture(
        &worktree,
        "cargo",
        &["upgrade", "--dry-run", "--incompatible", "allow"],
    )?);
    let audit = duct::cmd("cargo", ["audit", "--json", "--db"])
        .before_spawn({
            let db = plan::audit_db_dir(&root);
            move |command| {
                command.arg(&db);
                Ok(())
            }
        })
        .dir(&worktree)
        .unchecked()
        .stdout_capture()
        .stderr_capture()
        .run()?;
    let vulnerabilities = plan::audit_vulnerabilities(
        &String::from_utf8_lossy(&audit.stdout),
        &String::from_utf8_lossy(&audit.stderr),
    )?;

    capture(
        &worktree,
        "cargo",
        &[
            "upgrade",
            "--compatible",
            "allow",
            "--incompatible",
            "ignore",
        ],
    )?;
    duct::cmd("cargo", ["update"]).dir(&worktree).run()?;
    if has_changes(&worktree)? {
        if let Some(lint_tail) = lint(&worktree)? {
            let outcome = Outcome::CompatibleFailed { lint_tail };
            write_report(&root, date, &outcome, &outdated, &vulnerabilities)?;
            bail!(
                "lint failed after compatible bumps; worktree: {}",
                worktree.display()
            );
        }
        commit(&worktree, BumpKind::Compatible, &outdated)?;
    }

    capture(
        &worktree,
        "cargo",
        &[
            "upgrade",
            "--compatible",
            "allow",
            "--incompatible",
            "allow",
        ],
    )?;
    if has_changes(&worktree)? {
        if let Some(lint_tail) = lint(&worktree)? {
            let outcome = Outcome::MajorFailed { lint_tail };
            write_report(&root, date, &outcome, &outdated, &vulnerabilities)?;
            bail!(
                "lint failed after major bumps; worktree: {}",
                worktree.display()
            );
        }
        commit(&worktree, BumpKind::Major, &outdated)?;
    }

    write_report(&root, date, &Outcome::Passed, &outdated, &vulnerabilities)?;
    println!("Branch {branch} ready at {}", worktree.display());
    Ok(())
}
