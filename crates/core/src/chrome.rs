use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ProcessIdentity {
    pub pid: u32,
    pub started: String,
    pub command: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ChromeRecord {
    pub owner: ProcessIdentity,
    pub chrome: Option<ProcessIdentity>,
    pub profile: String,
}

pub const MAX_CONSECUTIVE_CHECK_ERRORS: u32 = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckFailure {
    Fatal,
    Transient,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Retry {
    Again { consecutive: u32 },
    GiveUp,
}

pub fn retry_after(failure: CheckFailure, consecutive_before: u32) -> Retry {
    let consecutive = consecutive_before.saturating_add(1);
    match failure {
        CheckFailure::Transient if consecutive < MAX_CONSECUTIVE_CHECK_ERRORS => {
            Retry::Again { consecutive }
        }
        _ => Retry::GiveUp,
    }
}

pub const REAPER_LOG_CAP_BYTES: u64 = 1024 * 1024;

pub fn reaper_log_line(
    unix_seconds: i64,
    reaper_pid: u32,
    chrome_pid: Option<u32>,
    message: &str,
) -> String {
    let timestamp = chrono::DateTime::from_timestamp(unix_seconds, 0)
        .map(|time| time.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
        .unwrap_or_else(|| unix_seconds.to_string());
    let chrome = chrome_pid.map_or_else(|| "-".to_string(), |pid| pid.to_string());
    let message = message.split_whitespace().collect::<Vec<_>>().join(" ");
    format!("{timestamp} reaper={reaper_pid} chrome={chrome} {message}\n")
}

pub fn reaper_log_needs_rotation(current_len: u64, line_len: usize, cap: u64) -> bool {
    current_len > 0 && current_len.saturating_add(line_len as u64) > cap
}

pub fn orphaned_and_ours(
    record: &ChromeRecord,
    owner: Option<&ProcessIdentity>,
    chrome: Option<&ProcessIdentity>,
) -> bool {
    owner != Some(&record.owner) && recorded_chrome_matches(record, chrome)
}

pub fn recorded_chrome_matches(record: &ChromeRecord, chrome: Option<&ProcessIdentity>) -> bool {
    let Some(chrome) = chrome else { return false };
    if record.profile.is_empty() || chrome.pid <= 1 || chrome.started.is_empty() {
        return false;
    }
    let profile_arg = format!(" --user-data-dir={}", record.profile);
    let profile_matches = chrome
        .command
        .match_indices(&profile_arg)
        .any(|(index, arg)| {
            chrome
                .command
                .get(index + arg.len()..)
                .is_some_and(|tail| tail.is_empty() || tail.starts_with(char::is_whitespace))
        });
    profile_matches
        && chrome.command.contains(" --remote-debugging-port=")
        && chrome
            .command
            .split_whitespace()
            .any(|arg| arg == "--headless=new")
        && !chrome.command.contains(" --type=")
        && record
            .chrome
            .as_ref()
            .is_none_or(|recorded| recorded == chrome)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessEntry {
    pub identity: ProcessIdentity,
    pub parent: u32,
    pub zombie: bool,
}

pub fn parse_process_line(line: &str) -> Option<ProcessEntry> {
    let (pid, rest) = line.trim_start().split_once(char::is_whitespace)?;
    let (parent, rest) = rest.trim_start().split_once(char::is_whitespace)?;
    let rest = rest.trim_start();
    let started = rest.get(..24)?.trim();
    let (state, command) = rest
        .get(24..)?
        .trim_start()
        .split_once(char::is_whitespace)?;
    Some(ProcessEntry {
        identity: ProcessIdentity {
            pid: pid.parse().ok()?,
            started: started.into(),
            command: command.trim().into(),
        },
        parent: parent.parse().ok()?,
        zombie: state.starts_with('Z'),
    })
}

pub fn is_running(table: &[ProcessEntry], process: &ProcessIdentity) -> bool {
    table
        .iter()
        .any(|entry| !entry.zombie && &entry.identity == process)
}

pub fn process_tree(root: &ProcessIdentity, table: &[ProcessEntry]) -> Vec<ProcessIdentity> {
    let mut processes = vec![root.clone()];
    if !is_running(table, root) {
        return processes;
    }
    let mut index = 0;
    while index < processes.len() {
        let parent = processes[index].pid;
        for entry in table {
            if entry.parent == parent
                && !entry.zombie
                && !processes
                    .iter()
                    .any(|process| process.pid == entry.identity.pid)
            {
                processes.push(entry.identity.clone());
            }
        }
        index += 1;
    }
    processes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(pid: u32, parent: u32, state: &str) -> ProcessEntry {
        parse_process_line(&format!(
            "{pid:>6} {parent:>6} Fri Nov 20 16:31:53 2026     {state}   chrome --flag {pid}"
        ))
        .unwrap()
    }

    #[test]
    fn reaper_log_line_has_timestamp_pids_and_one_line_message() {
        assert_eq!(
            reaper_log_line(1_700_000_000, 7, Some(42), "check failed:\nboom  now"),
            "2023-11-14T22:13:20Z reaper=7 chrome=42 check failed: boom now\n"
        );
        assert_eq!(
            reaper_log_line(0, 7, None, "fatal"),
            "1970-01-01T00:00:00Z reaper=7 chrome=- fatal\n"
        );
    }

    #[test]
    fn reaper_log_rotates_only_when_a_non_empty_file_would_pass_the_cap() {
        assert!(!reaper_log_needs_rotation(0, 100, 10));
        assert!(!reaper_log_needs_rotation(90, 10, 100));
        assert!(reaper_log_needs_rotation(91, 10, 100));
        assert!(!reaper_log_needs_rotation(10, 1, u64::MAX));
        assert!(reaper_log_needs_rotation(u64::MAX, 1, u64::MAX - 1));
    }

    #[test]
    fn process_line_parses_identity_parent_and_zombie_state() {
        let parsed = entry(42, 7, "Ss");
        assert_eq!(parsed.identity.pid, 42);
        assert_eq!(parsed.parent, 7);
        assert_eq!(parsed.identity.started, "Fri Nov 20 16:31:53 2026");
        assert_eq!(parsed.identity.command, "chrome --flag 42");
        assert!(!parsed.zombie);
        assert!(entry(42, 7, "Z").zombie);
        assert_eq!(parse_process_line(""), None);
        assert_eq!(parse_process_line("42 7 short"), None);
    }

    #[test]
    fn process_tree_walks_running_descendants_from_one_snapshot() {
        let table = vec![
            entry(10, 1, "S"),
            entry(11, 10, "S"),
            entry(12, 11, "S"),
            entry(13, 10, "Z"),
            entry(14, 1, "S"),
        ];
        let pids: Vec<u32> = process_tree(&table[0].identity, &table)
            .iter()
            .map(|process| process.pid)
            .collect();
        assert_eq!(pids, [10, 11, 12]);
        assert!(!is_running(&table, &table[3].identity));
    }

    #[test]
    fn process_tree_of_reused_root_pid_has_no_descendants() {
        let table = vec![entry(10, 1, "S"), entry(11, 10, "S")];
        let mut root = table[0].identity.clone();
        root.started = "Thu Nov 19 10:00:00 2026".into();
        assert_eq!(process_tree(&root, &table), [root]);
    }

    fn record() -> ChromeRecord {
        ChromeRecord {
            owner: ProcessIdentity {
                pid: 10,
                started: "owner start".into(),
                command: "mcptools mcp stdio".into(),
            },
            chrome: Some(ProcessIdentity {
                pid: 20,
                started: "chrome start".into(),
                command: "chrome --user-data-dir=/data/mcptools/chrome/profile-abc --remote-debugging-port=123 --headless=new".into(),
            }),
            profile: "/data/mcptools/chrome/profile-abc".into(),
        }
    }

    #[test]
    fn dead_owner_and_matching_chrome_is_orphaned() {
        let record = record();
        assert!(orphaned_and_ours(&record, None, record.chrome.as_ref()));
    }

    #[test]
    fn live_owner_or_missing_chrome_is_not_orphaned() {
        let record = record();
        assert!(!orphaned_and_ours(
            &record,
            Some(&record.owner),
            record.chrome.as_ref()
        ));
        assert!(!orphaned_and_ours(&record, None, None));
    }

    #[test]
    fn reused_owner_pid_does_not_protect_orphan() {
        let record = record();
        let mut owner = record.owner.clone();
        owner.started = "new start".into();
        assert!(orphaned_and_ours(
            &record,
            Some(&owner),
            record.chrome.as_ref()
        ));
    }

    #[test]
    fn reused_chrome_pid_or_wrong_profile_is_never_killed() {
        let record = record();
        let mut chrome = record.chrome.clone().unwrap();
        chrome.started = "new start".into();
        assert!(!orphaned_and_ours(&record, None, Some(&chrome)));
        chrome = record.chrome.clone().unwrap();
        chrome.command = "sleep 30".into();
        assert!(!orphaned_and_ours(&record, None, Some(&chrome)));
        let mut wrong_profile = record.clone();
        wrong_profile.profile.push_str("-other");
        assert!(!orphaned_and_ours(
            &wrong_profile,
            None,
            record.chrome.as_ref()
        ));
        wrong_profile.profile.clear();
        assert!(!orphaned_and_ours(
            &wrong_profile,
            None,
            record.chrome.as_ref()
        ));
    }

    #[test]
    fn pending_launch_requires_exact_profile_and_browser_flags() {
        let mut record = record();
        let chrome = record.chrome.take().unwrap();
        assert!(orphaned_and_ours(&record, None, Some(&chrome)));
        for command in [
            chrome.command.replace("profile-abc ", "profile-abc-extra "),
            chrome.command.replace("--headless=new", "--headless=newer"),
            chrome.command.replace("--remote-debugging-port=123", ""),
            format!("{} --type=renderer", chrome.command),
            "sleep 30".into(),
        ] {
            let unrelated = ProcessIdentity {
                command,
                ..chrome.clone()
            };
            assert!(!orphaned_and_ours(&record, None, Some(&unrelated)));
        }
    }

    #[test]
    fn profile_with_spaces_and_last_argument_matches() {
        let mut record = record();
        record.profile = "/data with spaces/mcptools/chrome/profile-abc".into();
        record.chrome = None;
        let chrome = ProcessIdentity {
            pid: 20,
            started: "chrome start".into(),
            command: format!(
                "chrome --headless=new --remote-debugging-port=123 --user-data-dir={}",
                record.profile
            ),
        };
        assert!(orphaned_and_ours(&record, None, Some(&chrome)));
        for pid in [0, 1] {
            assert!(!orphaned_and_ours(
                &record,
                None,
                Some(&ProcessIdentity {
                    pid,
                    ..chrome.clone()
                })
            ));
        }
    }
}

#[cfg(test)]
mod retry_tests {
    use super::*;

    #[test]
    fn fatal_failure_gives_up_at_once() {
        assert_eq!(retry_after(CheckFailure::Fatal, 0), Retry::GiveUp);
    }

    #[test]
    fn transient_failure_counts_up() {
        assert_eq!(
            retry_after(CheckFailure::Transient, 0),
            Retry::Again { consecutive: 1 }
        );
    }

    #[test]
    fn transient_failure_gives_up_at_the_cap() {
        assert_eq!(
            retry_after(CheckFailure::Transient, MAX_CONSECUTIVE_CHECK_ERRORS - 2),
            Retry::Again {
                consecutive: MAX_CONSECUTIVE_CHECK_ERRORS - 1
            }
        );
        assert_eq!(
            retry_after(CheckFailure::Transient, MAX_CONSECUTIVE_CHECK_ERRORS - 1),
            Retry::GiveUp
        );
    }

    #[test]
    fn counter_overflow_gives_up() {
        assert_eq!(
            retry_after(CheckFailure::Transient, u32::MAX),
            Retry::GiveUp
        );
    }
}
