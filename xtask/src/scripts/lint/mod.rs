pub mod chrome;
pub mod hooks;

use crate::cli::LintArgs;
use color_eyre::eyre::Result;
use duct::cmd;
use std::ffi::OsStr;
use std::fs;
use std::io::Write;

// ---------------------------------------------------------------------------
// Functional Core — pure types and logic, no I/O
// ---------------------------------------------------------------------------

/// Identifier for each check, used to match skip flags and fix-mode overrides.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CheckId {
    Fmt,
    Check,
    Clippy,
    Test,
    DocTest,
    Machete,
    Typos,
}

/// A lint check to execute.
struct Check {
    /// Identifier for skip/fix matching.
    id: CheckId,
    /// Human-readable name shown in output.
    name: &'static str,
    /// The program to invoke.
    program: &'static str,
    /// Arguments passed to the program.
    args: &'static [&'static str],
    /// When true, the check is skipped (not failed) if the tool is missing.
    optional: bool,
}

/// The outcome of running a single check.
#[derive(Debug)]
enum CheckOutcome {
    Passed { output: String },
    Failed { output: String },
    Skipped,
}

struct CheckResult {
    name: String,
    outcome: CheckOutcome,
}

/// The ordered pipeline of checks to run.
const CHECKS: &[Check] = &[
    Check {
        id: CheckId::Fmt,
        name: "cargo fmt --check",
        program: "cargo",
        args: &["fmt", "--check"],
        optional: false,
    },
    Check {
        id: CheckId::Check,
        name: "cargo check --all-targets",
        program: "cargo",
        args: &["check", "--all-targets"],
        optional: false,
    },
    Check {
        id: CheckId::Clippy,
        name: "cargo clippy --all-targets -- -D warnings",
        program: "cargo",
        args: &["clippy", "--all-targets", "--", "-D", "warnings"],
        optional: false,
    },
    Check {
        id: CheckId::Test,
        name: "cargo nextest run --all-targets",
        program: "cargo",
        args: &["nextest", "run", "--all-targets"],
        optional: false,
    },
    Check {
        id: CheckId::DocTest,
        name: "cargo test --doc",
        program: "cargo",
        args: &["test", "--doc"],
        optional: false,
    },
    Check {
        id: CheckId::Machete,
        name: "cargo machete",
        program: "cargo-machete",
        args: &[],
        optional: true,
    },
    Check {
        id: CheckId::Typos,
        name: "typos",
        program: "typos",
        args: &[],
        optional: false,
    },
];

/// Determine whether a check should be skipped based on the user's skip flags.
fn should_skip(id: CheckId, args: &LintArgs) -> bool {
    match id {
        CheckId::Fmt => args.no_fmt,
        CheckId::Check => args.no_check,
        CheckId::Clippy => args.no_clippy,
        CheckId::Test | CheckId::DocTest => args.no_test,
        CheckId::Machete => args.no_machete,
        CheckId::Typos => args.no_typos,
    }
}

/// Return the effective args for a check, accounting for `--fix` mode.
///
/// In fix mode:
/// - `fmt` drops `--check` so formatting is applied directly.
/// - `clippy` appends `--fix --allow-dirty` before the `--` separator.
/// - All other checks use their default args unchanged.
///
/// Returns `None` when the default static args should be used as-is.
fn fix_args(id: CheckId) -> Option<Vec<&'static str>> {
    match id {
        CheckId::Fmt => Some(vec!["fmt"]),
        CheckId::Clippy => Some(vec![
            "clippy",
            "--all-targets",
            "--fix",
            "--allow-dirty",
            "--",
            "-D",
            "warnings",
        ]),
        _ => None,
    }
}

/// Build a display name for a check from its program and effective args.
fn check_display_name(program: &str, args: &[&str]) -> String {
    format!("{} {}", program, args.join(" "))
}

fn scoped_args(id: CheckId, scope: chrome::TestScope) -> Option<Vec<&'static str>> {
    match (id, scope) {
        (CheckId::Test, chrome::TestScope::Full) => Some(vec![
            "nextest",
            "run",
            "--all-targets",
            "--profile",
            "nightly",
        ]),
        _ => None,
    }
}

pub const NEXTEST_MISSING: &str =
    "error: cargo-nextest not found; install it with: cargo install cargo-nextest --locked";

fn nextest_ready(probe: std::io::Result<bool>) -> Result<(), String> {
    match probe {
        Ok(true) => Ok(()),
        _ => Err(NEXTEST_MISSING.to_string()),
    }
}

/// Return whether an inherited environment variable should be stripped before
/// running `cargo-machete`.
///
/// `cargo xtask` runs via `cargo run`, which injects `CARGO` and package-scoped
/// `CARGO_*` variables (such as `CARGO_PKG_NAME` and `CARGO_MANIFEST_PATH`).
/// Removing those invocation-scoped variables while preserving user-level
/// settings (`CARGO_HOME`, `CARGO_TARGET_DIR`, etc.) lets `cargo-machete` run
/// cleanly against the repository.
fn should_clear_cargo_env(key: &OsStr) -> bool {
    let Some(name) = key.to_str() else {
        return false;
    };
    matches!(
        name,
        "CARGO"
            | "CARGO_MANIFEST_DIR"
            | "CARGO_MANIFEST_PATH"
            | "CARGO_CRATE_NAME"
            | "CARGO_BIN_NAME"
            | "CARGO_PRIMARY_PACKAGE"
            | "CARGO_TARGET_TMPDIR"
    ) || name.starts_with("CARGO_PKG_")
        || name.starts_with("CARGO_BIN_EXE_")
}

/// Determine the outcome of a check from its process spawn/execution result.
///
/// An optional check is marked `Skipped` only when spawning the program fails
/// with `io::ErrorKind::NotFound` (the binary is not installed). Once the
/// process starts, any non-zero exit is a failure regardless of output text.
fn determine_outcome(
    run_result: std::io::Result<(bool, String)>,
    optional: bool,
) -> std::io::Result<CheckOutcome> {
    match run_result {
        Ok((true, output)) => Ok(CheckOutcome::Passed { output }),
        Ok((false, output)) => Ok(CheckOutcome::Failed { output }),
        Err(err) if optional && err.kind() == std::io::ErrorKind::NotFound => {
            Ok(CheckOutcome::Skipped)
        }
        Err(err) => Err(err),
    }
}

/// Format a single check result as a log entry.
fn format_log_entry(result: &CheckResult) -> String {
    match &result.outcome {
        CheckOutcome::Skipped => {
            format!("=== {} ===\n[skipped — tool not installed]\n", result.name)
        }
        CheckOutcome::Passed { output } | CheckOutcome::Failed { output } => {
            format!("=== {} ===\n{}\n", result.name, output)
        }
    }
}

/// Build the final log path line printed on every run.
fn format_log_path_line(log_path: &str) -> String {
    format!("log: {log_path}")
}

// ---------------------------------------------------------------------------
// Imperative Shell — I/O, side effects, orchestration
// ---------------------------------------------------------------------------

pub fn run(args: &LintArgs) -> Result<()> {
    if args.install_hooks {
        return hooks::install_hooks();
    }
    if args.uninstall_hooks {
        return hooks::uninstall_hooks();
    }
    if args.hooks_status {
        return hooks::show_status();
    }
    if args.test_hooks {
        return hooks::test_hooks();
    }

    let fix = args.fix || args.staged_only;

    let staged_files = if args.staged_only {
        Some(collect_staged_rust_files()?)
    } else {
        None
    };

    let log_path = resolve_log_path()?;
    let mut log_file = fs::File::create(&log_path)?;

    let mut failed_check: Option<String> = None;

    let scope = chrome::test_scope(
        args.require_chrome,
        chrome::ci_enabled(std::env::var("CI").ok().as_deref()),
    );
    let chrome = if should_skip(CheckId::Test, args) {
        None
    } else {
        if let Err(message) = nextest_ready(nextest_probe()) {
            println!("{message}");
            std::process::exit(1);
        }
        match (scope, chrome::detect()) {
            (chrome::TestScope::Full, chrome::Detection::Missing) => {
                println!("{}", chrome::FAIL_NOTICE);
                std::process::exit(1);
            }
            (chrome::TestScope::Full, chrome::Detection::Found(path)) => Some(path),
            (chrome::TestScope::Everyday, _) => None,
        }
    };

    for check in CHECKS {
        if should_skip(check.id, args) {
            continue;
        }

        let effective_args: Option<Vec<&str>> = if fix {
            fix_args(check.id)
        } else {
            scoped_args(check.id, scope)
        };

        let effective_name = match &effective_args {
            Some(overrides) => check_display_name(check.program, overrides),
            None => check.name.to_string(),
        };

        let result = run_check(
            check,
            effective_name,
            effective_args.as_deref(),
            chrome.as_deref(),
        )?;

        write!(log_file, "{}", format_log_entry(&result))?;

        match result.outcome {
            CheckOutcome::Skipped => {
                if args.verbose {
                    println!("[skip] {} (not installed)", result.name);
                }
            }
            CheckOutcome::Passed { ref output } => {
                if args.verbose {
                    print!("{output}");
                }
            }
            CheckOutcome::Failed { ref output } => {
                print!("{output}");
                failed_check = Some(result.name.clone());
                break;
            }
        }
    }

    let log_path_line = format_log_path_line(&log_path);

    if let Some(name) = failed_check {
        println!("\nlint failed at: {name}");
        println!("{log_path_line}");
        drop(log_file);
        std::process::exit(1);
    }

    if let Some(files) = staged_files {
        restage_files(&files)?;
    }

    println!("{log_path_line}");
    Ok(())
}

fn nextest_probe() -> std::io::Result<bool> {
    cmd("cargo", ["nextest", "--version"])
        .stdout_null()
        .stderr_null()
        .unchecked()
        .run()
        .map(|output| output.status.success())
}

fn run_check(
    check: &Check,
    name: String,
    override_args: Option<&[&str]>,
    chrome: Option<&std::path::Path>,
) -> Result<CheckResult> {
    let args: &[&str] = override_args.unwrap_or(check.args);

    let mut command = cmd(check.program, args);
    if let (CheckId::Test, Some(path)) = (check.id, chrome) {
        command = command.env("CHROME", path);
    }
    if check.id == CheckId::Machete {
        for (key, _) in std::env::vars_os() {
            if should_clear_cargo_env(&key) {
                command = command.env_remove(key);
            }
        }
    }
    let run_result = command
        .stderr_to_stdout()
        .stdout_capture()
        .unchecked()
        .run()
        .map(|output| {
            (
                output.status.success(),
                String::from_utf8_lossy(&output.stdout).into_owned(),
            )
        });

    let outcome = determine_outcome(run_result, check.optional)?;
    Ok(CheckResult { name, outcome })
}

fn resolve_log_path() -> Result<String> {
    let target_dir = std::env::current_dir()?.join("target");
    fs::create_dir_all(&target_dir)?;
    let log_path = target_dir.join("xtask-lint.log");
    Ok(log_path.to_string_lossy().into_owned())
}

fn collect_staged_rust_files() -> Result<Vec<String>> {
    let output = cmd!(
        "git",
        "diff",
        "--cached",
        "--name-only",
        "--diff-filter=ACM"
    )
    .stdout_capture()
    .run()?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    Ok(stdout
        .lines()
        .filter(|l| l.ends_with(".rs"))
        .map(String::from)
        .collect())
}

/// Re-stage a pre-collected list of .rs files.
///
/// Called after a successful pipeline run in `--staged-only` mode so that
/// formatting changes applied by `cargo fmt` are included in the commit.
fn restage_files(files: &[String]) -> Result<()> {
    if !files.is_empty() {
        let mut args = vec!["add"];
        args.extend(files.iter().map(|s| s.as_str()));
        cmd("git", &args).run()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_check() -> &'static Check {
        CHECKS
            .iter()
            .find(|check| check.id == CheckId::Test)
            .unwrap()
    }

    #[test]
    fn everyday_test_check_runs_nextest_default_profile() {
        let check = test_check();
        assert_eq!(check.program, "cargo");
        assert_eq!(check.args, &["nextest", "run", "--all-targets"]);
        assert_eq!(
            scoped_args(CheckId::Test, chrome::TestScope::Everyday),
            None
        );
    }

    #[test]
    fn full_scope_runs_nextest_nightly_profile() {
        let args = scoped_args(CheckId::Test, chrome::TestScope::Full).expect("full args");
        assert_eq!(
            args,
            vec!["nextest", "run", "--all-targets", "--profile", "nightly"]
        );
    }

    #[test]
    fn scope_changes_only_the_test_check() {
        for check in CHECKS.iter().filter(|check| check.id != CheckId::Test) {
            assert_eq!(scoped_args(check.id, chrome::TestScope::Full), None);
        }
    }

    #[test]
    fn doctests_run_right_after_nextest() {
        let position = CHECKS
            .iter()
            .position(|check| check.id == CheckId::Test)
            .unwrap();
        let doc = &CHECKS[position + 1];
        assert_eq!(doc.id, CheckId::DocTest);
        assert_eq!(doc.program, "cargo");
        assert_eq!(doc.args, &["test", "--doc"]);
    }

    #[test]
    fn no_test_flag_skips_nextest_and_doctests() {
        let mut args = default_lint_args();
        args.no_test = true;
        assert!(should_skip(CheckId::Test, &args));
        assert!(should_skip(CheckId::DocTest, &args));
    }

    #[test]
    fn nextest_probe_success_is_ready() {
        assert_eq!(nextest_ready(Ok(true)), Ok(()));
    }

    #[test]
    fn nextest_missing_names_install_command() {
        let not_found = std::io::Error::from(std::io::ErrorKind::NotFound);
        for probe in [Ok(false), Err(not_found)] {
            let message = nextest_ready(probe).expect_err("missing nextest");
            assert!(
                message.contains("cargo install cargo-nextest --locked"),
                "{message}"
            );
        }
        assert_eq!(nextest_ready(Ok(false)), Err(NEXTEST_MISSING.to_string()));
    }

    fn nextest_config() -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../.config/nextest.toml");
        std::fs::read_to_string(path).expect("read .config/nextest.toml")
    }

    #[test]
    fn nextest_default_profile_excludes_chrome_tests_with_one_rule() {
        let config = nextest_config();
        let default = config.split("[profile.nightly]").next().unwrap();
        assert!(default.contains("default-filter = \"not test(/(^|::)real_chrome_/)\""));
        assert_eq!(config.matches("real_chrome_/").count(), 1);
    }

    #[test]
    fn nextest_nightly_profile_runs_everything() {
        let config = nextest_config();
        let nightly = config
            .split("[profile.nightly]")
            .nth(1)
            .expect("nightly profile");
        assert!(nightly.contains("default-filter = \"all()\""));
    }

    #[test]
    fn nextest_reports_slow_tests_in_every_profile() {
        let config = nextest_config();
        assert_eq!(config.matches("slow-timeout").count(), 2);
    }

    #[test]
    fn nextest_serializes_shared_state_with_test_groups() {
        let config = nextest_config();
        assert!(config.contains("[test-groups."));
        assert!(config.contains("max-threads = 1"));
    }

    #[test]
    fn test_should_clear_cargo_env_strips_invocation_vars_only() {
        for key in [
            "CARGO",
            "CARGO_MANIFEST_DIR",
            "CARGO_MANIFEST_PATH",
            "CARGO_PKG_NAME",
            "CARGO_PKG_VERSION",
            "CARGO_CRATE_NAME",
            "CARGO_BIN_NAME",
            "CARGO_BIN_EXE_xtask",
            "CARGO_PRIMARY_PACKAGE",
            "CARGO_TARGET_TMPDIR",
        ] {
            assert!(
                should_clear_cargo_env(OsStr::new(key)),
                "expected {key} to be cleared"
            );
        }

        for key in ["CARGO_HOME", "CARGO_TARGET_DIR", "PATH", "HOME"] {
            assert!(
                !should_clear_cargo_env(OsStr::new(key)),
                "expected {key} to be preserved"
            );
        }
    }

    #[test]
    fn test_format_log_entry_passed() {
        let result = CheckResult {
            name: "cargo fmt --check".to_string(),
            outcome: CheckOutcome::Passed {
                output: "all good\n".to_string(),
            },
        };
        let entry = format_log_entry(&result);
        assert!(entry.contains("=== cargo fmt --check ==="));
        assert!(entry.contains("all good"));
    }

    #[test]
    fn test_format_log_entry_failed() {
        let result = CheckResult {
            name: "cargo clippy".to_string(),
            outcome: CheckOutcome::Failed {
                output: "error: something wrong\n".to_string(),
            },
        };
        let entry = format_log_entry(&result);
        assert!(entry.contains("=== cargo clippy ==="));
        assert!(entry.contains("error: something wrong"));
    }

    #[test]
    fn test_format_log_entry_skipped() {
        let result = CheckResult {
            name: "cargo machete".to_string(),
            outcome: CheckOutcome::Skipped,
        };
        let entry = format_log_entry(&result);
        assert!(entry.contains("=== cargo machete ==="));
        assert!(entry.contains("[skipped"));
    }

    #[test]
    fn test_format_log_path_line() {
        let line = format_log_path_line("/abs/path/target/xtask-lint.log");
        assert_eq!(line, "log: /abs/path/target/xtask-lint.log");
    }

    /// Helper: build a LintArgs with all flags defaulted to false.
    fn default_lint_args() -> LintArgs {
        LintArgs {
            verbose: false,
            no_fmt: false,
            no_check: false,
            no_clippy: false,
            no_test: false,
            no_machete: false,
            no_typos: false,
            require_chrome: false,
            fix: false,
            staged_only: false,
            install_hooks: false,
            uninstall_hooks: false,
            hooks_status: false,
            test_hooks: false,
        }
    }

    #[test]
    fn test_should_skip_respects_each_flag() {
        let mut args = default_lint_args();

        // Nothing skipped by default.
        assert!(!should_skip(CheckId::Fmt, &args));
        assert!(!should_skip(CheckId::Check, &args));
        assert!(!should_skip(CheckId::Clippy, &args));
        assert!(!should_skip(CheckId::Test, &args));
        assert!(!should_skip(CheckId::Machete, &args));
        assert!(!should_skip(CheckId::Typos, &args));

        // Each flag skips only its corresponding check.
        args.no_fmt = true;
        assert!(should_skip(CheckId::Fmt, &args));
        assert!(!should_skip(CheckId::Check, &args));

        args.no_check = true;
        assert!(should_skip(CheckId::Check, &args));

        args.no_clippy = true;
        assert!(should_skip(CheckId::Clippy, &args));

        args.no_test = true;
        assert!(should_skip(CheckId::Test, &args));

        args.no_machete = true;
        assert!(should_skip(CheckId::Machete, &args));

        args.no_typos = true;
        assert!(should_skip(CheckId::Typos, &args));
    }

    #[test]
    fn test_fix_args_fmt_drops_check_flag() {
        let args = fix_args(CheckId::Fmt).expect("fmt should have fix args");
        assert_eq!(args, vec!["fmt"]);
        assert!(!args.contains(&"--check"));
    }

    #[test]
    fn test_fix_args_clippy_adds_fix_allow_dirty() {
        let args = fix_args(CheckId::Clippy).expect("clippy should have fix args");
        assert!(args.contains(&"--fix"));
        assert!(args.contains(&"--allow-dirty"));
        // Should still have the -D warnings after --
        assert!(args.contains(&"-D"));
        assert!(args.contains(&"warnings"));
    }

    #[test]
    fn test_fix_args_returns_none_for_unmodified_checks() {
        assert!(fix_args(CheckId::Check).is_none());
        assert!(fix_args(CheckId::Test).is_none());
        assert!(fix_args(CheckId::DocTest).is_none());
        assert!(fix_args(CheckId::Machete).is_none());
        assert!(fix_args(CheckId::Typos).is_none());
    }

    #[test]
    fn test_determine_outcome_passed() {
        let outcome = determine_outcome(Ok((true, "all good\n".to_string())), false).unwrap();
        assert!(matches!(outcome, CheckOutcome::Passed { output } if output == "all good\n"));
    }

    #[test]
    fn test_determine_outcome_failed() {
        let outcome =
            determine_outcome(Ok((false, "error: something wrong\n".to_string())), false).unwrap();
        assert!(
            matches!(outcome, CheckOutcome::Failed { output } if output == "error: something wrong\n")
        );
    }

    #[test]
    fn test_determine_outcome_skipped_optional_tool_not_found() {
        let err = std::io::Error::new(std::io::ErrorKind::NotFound, "binary not found");
        let outcome = determine_outcome(Err(err), true).unwrap();
        assert!(matches!(outcome, CheckOutcome::Skipped));
    }

    #[test]
    fn test_determine_outcome_required_tool_not_found_returns_err() {
        let err = std::io::Error::new(std::io::ErrorKind::NotFound, "binary not found");
        let result = determine_outcome(Err(err), false);
        assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::NotFound);
    }

    #[test]
    fn test_determine_outcome_optional_other_spawn_error_returns_err() {
        let err = std::io::Error::new(std::io::ErrorKind::PermissionDenied, "permission denied");
        let result = determine_outcome(Err(err), true);
        assert_eq!(
            result.unwrap_err().kind(),
            std::io::ErrorKind::PermissionDenied
        );
    }

    #[test]
    fn test_determine_outcome_optional_but_real_failure() {
        // Optional tool that IS installed but fails with a real error should still fail.
        let outcome = determine_outcome(
            Ok((false, "error[E0308]: mismatched types\n".to_string())),
            true,
        )
        .unwrap();
        assert!(
            matches!(outcome, CheckOutcome::Failed { output } if output == "error[E0308]: mismatched types\n")
        );
    }

    #[test]
    fn test_check_display_name() {
        assert_eq!(check_display_name("cargo", &["fmt"]), "cargo fmt");
        assert_eq!(
            check_display_name(
                "cargo",
                &[
                    "clippy",
                    "--all-targets",
                    "--fix",
                    "--allow-dirty",
                    "--",
                    "-D",
                    "warnings"
                ]
            ),
            "cargo clippy --all-targets --fix --allow-dirty -- -D warnings"
        );
    }

    #[test]
    fn test_typos_check_configuration() {
        let typos_check = CHECKS.iter().find(|c| c.id == CheckId::Typos);
        assert!(typos_check.is_some(), "typos check should exist");
        let check = typos_check.unwrap();
        assert_eq!(check.program, "typos");
        assert_eq!(check.args, &[] as &[&str]);
        assert!(!check.optional, "typos should not be optional");
    }

    #[test]
    fn test_optional_tool_output_with_no_such_file_is_failure_not_skipped() {
        let outcome = determine_outcome(
            Ok((
                false,
                "machete: IO error for operation on machete: No such file or directory (os error 2)\n"
                    .to_string(),
            )),
            true,
        )
        .unwrap();
        assert!(
            matches!(outcome, CheckOutcome::Failed { .. }),
            "expected Failed when optional tool fails with 'No such file or directory' in output, got {outcome:?}"
        );
    }

    #[test]
    fn test_run_check_missing_optional_binary_is_skipped() {
        let check = Check {
            id: CheckId::Machete,
            name: "missing-tool",
            program: "definitely-not-an-installed-lint-binary-guz-1818",
            args: &[],
            optional: true,
        };
        let result = run_check(&check, check.name.to_string(), None, None)
            .expect("missing optional binary should skip rather than error");
        assert!(
            matches!(result.outcome, CheckOutcome::Skipped),
            "expected Skipped for missing optional binary, got {:?}",
            result.outcome
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_run_check_optional_tool_failing_with_no_such_file_output_is_failed() {
        let check = Check {
            id: CheckId::Machete,
            name: "fake-machete",
            program: "sh",
            args: &[
                "-c",
                "echo 'machete: IO error for operation on machete: No such file or directory (os error 2)' >&2; exit 2",
            ],
            optional: true,
        };
        let result = run_check(&check, check.name.to_string(), None, None)
            .expect("spawned optional tool should return CheckResult");
        assert!(
            matches!(result.outcome, CheckOutcome::Failed { ref output } if output.contains("No such file or directory")),
            "expected Failed for optional tool whose output mentions No such file or directory, got {:?}",
            result.outcome
        );
    }

    /// Return whether `program` resolves to an executable file on `PATH`.
    fn program_on_path(program: &str) -> bool {
        let Some(path_var) = std::env::var_os("PATH") else {
            return false;
        };
        let filename = format!("{program}{}", std::env::consts::EXE_SUFFIX);
        std::env::split_paths(&path_var).any(|dir| {
            let candidate = dir.join(&filename);
            let Ok(meta) = fs::metadata(&candidate) else {
                return false;
            };
            if !meta.is_file() {
                return false;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                meta.permissions().mode() & 0o111 != 0
            }
            #[cfg(not(unix))]
            {
                true
            }
        })
    }

    #[test]
    fn test_machete_check_actually_runs_under_lint() {
        let check = CHECKS
            .iter()
            .find(|c| c.id == CheckId::Machete)
            .expect("machete check should exist");
        let result = run_check(check, check.name.to_string(), None, None)
            .expect("run_check for machete should not error");
        if program_on_path(check.program) {
            assert!(
                matches!(result.outcome, CheckOutcome::Passed { .. }),
                "expected cargo machete to run and pass under lint when installed on PATH, got {:?}",
                result.outcome
            );
        } else {
            assert!(
                matches!(result.outcome, CheckOutcome::Skipped),
                "expected cargo machete to be Skipped when absent from PATH, got {:?}",
                result.outcome
            );
        }
    }
}
