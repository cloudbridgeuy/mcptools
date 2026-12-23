use clap::{Args, Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(name = "xtasks")]
#[command(about = "Run project tasks using rust instead of scripts")]
pub struct App {
    #[command(subcommand)]
    pub command: Option<Commands>,
}

#[derive(Debug, Subcommand)]
pub enum Commands {
    /// Builds a binary and installs it at the given path
    Install(InstallArgs),
    #[command(about = "Check release rules; scripts/release.sh publishes")]
    Release(ReleaseArgs),
    /// Download and install binary from GitHub releases
    InstallBinary(InstallBinaryArgs),
    /// Run all code quality checks (fmt, check, clippy, test, machete)
    Lint(LintArgs),
    /// Update dependencies on a fresh deps/<date> worktree; manage the nightly schedule
    Deps(DepsArgs),
}

#[derive(Args, Debug)]
pub struct DepsArgs {
    #[command(subcommand)]
    pub action: Option<DepsAction>,
}

#[derive(Debug, Subcommand)]
pub enum DepsAction {
    /// Write the nightly launchd plist to ~/Library/LaunchAgents
    InstallSchedule(ScheduleArgs),
    /// Remove the nightly launchd plist
    UninstallSchedule,
}

#[derive(Args, Debug)]
pub struct ScheduleArgs {
    /// Hour of day (0-23)
    #[arg(long, default_value_t = 3, value_parser = clap::value_parser!(u8).range(0..24))]
    pub hour: u8,

    /// Minute of hour (0-59)
    #[arg(long, default_value_t = 0, value_parser = clap::value_parser!(u8).range(0..60))]
    pub minute: u8,

    /// Chrome binary for lint inside the job (defaults to $CHROME, then stable Chrome)
    #[arg(long)]
    pub chrome: Option<std::path::PathBuf>,
}

#[derive(Args, Debug)]
pub struct InstallArgs {
    /// Name of the binary to install (defaults to "mcptools")
    #[arg(short, long, default_value = "mcptools")]
    pub name: String,

    /// Directory to install the binary to (defaults to ~/.local/bin)
    #[arg(short, long)]
    pub path: Option<String>,
}

#[derive(Args, Debug)]
pub struct ReleaseArgs {
    #[command(subcommand)]
    pub action: ReleaseAction,
}

#[derive(Debug, Subcommand)]
pub enum ReleaseAction {
    #[command(
        about = "Print the release plan on stderr and the approved version on stdout; changes nothing"
    )]
    Plan {
        #[arg(help = "Version to release (defaults to the minimum the commits require)")]
        version: Option<semver::Version>,
    },
    #[command(about = "Fail unless the tag, the crate version and Cargo.lock agree")]
    VerifyTag {
        #[arg(help = "Release tag, such as v1.2.3")]
        tag: String,
    },
}

#[derive(Args, Debug)]
pub struct InstallBinaryArgs {
    /// Installation directory (defaults to /usr/local/bin or ~/.local/bin)
    #[arg(short = 'd', long)]
    pub install_dir: Option<String>,

    /// Specific version to install (defaults to latest)
    #[arg(short, long)]
    pub version: Option<String>,
}

#[derive(Args, Debug)]
pub struct LintArgs {
    /// Print all output, not just errors
    #[arg(long)]
    pub verbose: bool,

    /// Skip cargo fmt check
    #[arg(long)]
    pub no_fmt: bool,

    /// Skip cargo check
    #[arg(long)]
    pub no_check: bool,

    /// Skip cargo clippy
    #[arg(long)]
    pub no_clippy: bool,

    /// Skip cargo test
    #[arg(long)]
    pub no_test: bool,

    /// Skip cargo machete
    #[arg(long)]
    pub no_machete: bool,

    /// Skip typos check
    #[arg(long)]
    pub no_typos: bool,

    /// Fail instead of skipping browser tests when Chrome 156+ is not found
    #[arg(long)]
    pub require_chrome: bool,

    /// Auto-fix where possible (fmt applies formatting, clippy applies fixes)
    #[arg(long)]
    pub fix: bool,

    /// Run in pre-commit hook mode (implies --fix, re-stages .rs files)
    #[arg(long, hide = true)]
    pub staged_only: bool,

    /// Install git pre-commit hook
    #[arg(long, conflicts_with_all = ["uninstall_hooks", "hooks_status", "test_hooks"])]
    pub install_hooks: bool,

    /// Uninstall git pre-commit hook
    #[arg(long, conflicts_with_all = ["install_hooks", "hooks_status", "test_hooks"])]
    pub uninstall_hooks: bool,

    /// Show git hook installation status
    #[arg(long, conflicts_with_all = ["install_hooks", "uninstall_hooks", "test_hooks"])]
    pub hooks_status: bool,

    /// Test git hook executability
    #[arg(long, conflicts_with_all = ["install_hooks", "uninstall_hooks", "hooks_status"])]
    pub test_hooks: bool,
}
