use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Job {
    Deps,
    NightlyTests,
}

pub const JOBS: [Job; 2] = [Job::Deps, Job::NightlyTests];

impl Job {
    pub fn label(self) -> &'static str {
        match self {
            Job::Deps => "com.mcptools.deps",
            Job::NightlyTests => "com.mcptools.nightly-tests",
        }
    }

    fn log_name(self) -> &'static str {
        match self {
            Job::Deps => "mcptools-deps.log",
            Job::NightlyTests => "mcptools-nightly-tests.log",
        }
    }

    fn hour(self, scheduled: u8) -> u8 {
        match self {
            Job::Deps => scheduled,
            Job::NightlyTests => (scheduled + 1) % 24,
        }
    }

    fn arguments(self, log: &str) -> Vec<String> {
        match self {
            Job::Deps => ["/usr/bin/env", "cargo", "xtask", "deps"]
                .map(String::from)
                .to_vec(),
            Job::NightlyTests => vec![
                "/bin/sh".to_string(),
                "-c".to_string(),
                format!(
                    "cargo xtask lint --verbose --require-chrome || {{ osascript -e 'display notification \"nightly full lint failed, see {log}\" with title \"mcptools\"'; exit 1; }}"
                ),
            ],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Schedule {
    pub repo_root: PathBuf,
    pub home: PathBuf,
    pub hour: u8,
    pub minute: u8,
    pub chrome: Option<PathBuf>,
}

pub fn plist_path(home: &Path, job: Job) -> PathBuf {
    home.join("Library/LaunchAgents")
        .join(format!("{}.plist", job.label()))
}

pub fn log_path(home: &Path, job: Job) -> PathBuf {
    home.join("Library/Logs").join(job.log_name())
}

fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

pub fn resolve_chrome(
    flag: Option<PathBuf>,
    env: Option<PathBuf>,
    installed: &[PathBuf],
) -> Option<PathBuf> {
    flag.or(env).or_else(|| installed.first().cloned())
}

pub fn render_plist(schedule: &Schedule, job: Job) -> String {
    let home = schedule.home.to_string_lossy();
    let log_file = log_path(&schedule.home, job).to_string_lossy().into_owned();
    let log = escape(&log_file);
    let arguments = job
        .arguments(&log_file)
        .iter()
        .map(|argument| format!("        <string>{}</string>\n", escape(argument)))
        .collect::<String>();
    let working_dir = escape(&schedule.repo_root.to_string_lossy());
    let chrome = schedule
        .chrome
        .as_ref()
        .map(|chrome| {
            format!(
                "        <key>CHROME</key>\n        <string>{}</string>\n",
                escape(&chrome.to_string_lossy())
            )
        })
        .unwrap_or_default();
    let path = escape(&format!(
        "{home}/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin"
    ));
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>{label}</string>
    <key>ProgramArguments</key>
    <array>
{arguments}    </array>
    <key>WorkingDirectory</key>
    <string>{working_dir}</string>
    <key>EnvironmentVariables</key>
    <dict>
        <key>PATH</key>
        <string>{path}</string>
        <key>MCPTOOLS_CONFIG</key>
        <string>/dev/null</string>
        <key>OPENAI_API_KEY</key>
        <string></string>
{chrome}    </dict>
    <key>StartCalendarInterval</key>
    <dict>
        <key>Hour</key>
        <integer>{hour}</integer>
        <key>Minute</key>
        <integer>{minute}</integer>
    </dict>
    <key>StandardOutPath</key>
    <string>{log}</string>
    <key>StandardErrorPath</key>
    <string>{log}</string>
</dict>
</plist>
"#,
        label = job.label(),
        hour = job.hour(schedule.hour),
        minute = schedule.minute,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn schedule() -> Schedule {
        Schedule {
            repo_root: PathBuf::from("/Users/me/mcptools"),
            home: PathBuf::from("/Users/me"),
            hour: 3,
            minute: 15,
            chrome: Some(PathBuf::from("/Apps/Chrome 156/chrome")),
        }
    }

    #[test]
    fn nightly_tests_job_has_own_label_log_and_plist() {
        let home = Path::new("/Users/me");
        assert_eq!(
            plist_path(home, Job::NightlyTests),
            PathBuf::from("/Users/me/Library/LaunchAgents/com.mcptools.nightly-tests.plist")
        );
        assert_eq!(
            log_path(home, Job::NightlyTests),
            PathBuf::from("/Users/me/Library/Logs/mcptools-nightly-tests.log")
        );
    }

    #[test]
    fn nightly_tests_plist_runs_full_lint_and_notifies_on_failure() {
        let plist = render_plist(&schedule(), Job::NightlyTests);
        assert!(plist.contains("<string>com.mcptools.nightly-tests</string>"));
        assert!(plist.contains("--require-chrome"));
        assert!(plist.contains("display notification"));
        assert!(plist.contains("<key>Hour</key>\n        <integer>4</integer>"));
        assert!(
            plist.contains("<string>/Users/me/Library/Logs/mcptools-nightly-tests.log</string>")
        );
    }

    #[test]
    fn nightly_tests_hour_wraps_at_midnight() {
        let mut spec = schedule();
        spec.hour = 23;
        let plist = render_plist(&spec, Job::NightlyTests);
        assert!(plist.contains("<key>Hour</key>\n        <integer>0</integer>"));
    }

    #[test]
    fn plist_path_is_in_launch_agents() {
        assert_eq!(
            plist_path(Path::new("/Users/me"), Job::Deps),
            PathBuf::from("/Users/me/Library/LaunchAgents/com.mcptools.deps.plist")
        );
    }

    #[test]
    fn log_path_is_known_location() {
        assert_eq!(
            log_path(Path::new("/Users/me"), Job::Deps),
            PathBuf::from("/Users/me/Library/Logs/mcptools-deps.log")
        );
    }

    #[test]
    fn plist_has_label_and_command() {
        let plist = render_plist(&schedule(), Job::Deps);
        assert!(plist.starts_with("<?xml"));
        assert!(plist.contains("<string>com.mcptools.deps</string>"));
        assert!(plist.contains("<string>cargo</string>"));
        assert!(plist.contains("<string>xtask</string>"));
        assert!(plist.contains("<string>deps</string>"));
    }

    #[test]
    fn plist_runs_nightly_at_given_time() {
        let plist = render_plist(&schedule(), Job::Deps);
        assert!(plist.contains("<key>Hour</key>\n        <integer>3</integer>"));
        assert!(plist.contains("<key>Minute</key>\n        <integer>15</integer>"));
    }

    #[test]
    fn plist_sets_working_dir_logs_and_path() {
        let plist = render_plist(&schedule(), Job::Deps);
        assert!(
            plist.contains("<key>WorkingDirectory</key>\n    <string>/Users/me/mcptools</string>")
        );
        assert!(plist.contains("<string>/Users/me/Library/Logs/mcptools-deps.log</string>"));
        assert!(plist.contains("/Users/me/.cargo/bin"));
    }

    #[test]
    fn plist_escapes_xml_in_paths() {
        let mut spec = schedule();
        spec.repo_root = PathBuf::from("/Users/me/a&b<c>");
        let plist = render_plist(&spec, Job::Deps);
        assert!(plist.contains("/Users/me/a&amp;b&lt;c&gt;"));
    }

    #[test]
    fn plist_pins_config_blanks_openai_and_sets_chrome() {
        let plist = render_plist(&schedule(), Job::Deps);
        assert!(plist.contains("<key>MCPTOOLS_CONFIG</key>\n        <string>/dev/null</string>"));
        assert!(plist.contains("<key>OPENAI_API_KEY</key>\n        <string></string>"));
        assert!(
            plist.contains("<key>CHROME</key>\n        <string>/Apps/Chrome 156/chrome</string>")
        );
    }

    #[test]
    fn plist_omits_chrome_when_unresolved() {
        let mut spec = schedule();
        spec.chrome = None;
        let plist = render_plist(&spec, Job::Deps);
        assert!(!plist.contains("<key>CHROME</key>"));
        assert!(plist.contains("<key>MCPTOOLS_CONFIG</key>"));
    }

    #[test]
    fn resolve_chrome_prefers_flag_then_env_then_installed() {
        let flag = Some(PathBuf::from("/flag"));
        let env = Some(PathBuf::from("/env"));
        let installed = [PathBuf::from("/installed")];
        assert_eq!(resolve_chrome(flag.clone(), env.clone(), &installed), flag);
        assert_eq!(resolve_chrome(None, env.clone(), &installed), env);
        assert_eq!(
            resolve_chrome(None, None, &installed),
            Some(PathBuf::from("/installed"))
        );
        assert_eq!(resolve_chrome(None, None, &[]), None);
    }
}
