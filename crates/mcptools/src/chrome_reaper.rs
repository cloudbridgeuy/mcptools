use crate::prelude::*;
use mcptools_core::chrome::{
    is_running, orphaned_and_ours, parse_process_line, reaper_log_line, reaper_log_needs_rotation,
    recorded_chrome_matches, retry_after, CheckFailure, ChromeRecord, ProcessEntry,
    ProcessIdentity, Retry, MAX_CONSECUTIVE_CHECK_ERRORS, REAPER_LOG_CAP_BYTES,
};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

#[derive(Debug, clap::Args)]
pub struct App {
    #[arg(long)]
    record: PathBuf,
}

pub(crate) struct LaunchGuard {
    record: PathBuf,
    pub(crate) profile: PathBuf,
    armed: bool,
}

fn directory() -> Result<PathBuf> {
    Ok(std::path::absolute(
        crate::plan_store::data_dir()?.join("chrome"),
    )?)
}

pub(crate) fn inspect(pid: u32) -> Result<Option<ProcessIdentity>> {
    if pid <= 1 {
        return Ok(None);
    }
    let output = run_ps(
        Command::new("ps")
            .env("LC_ALL", "C")
            .args(["-ww", "-p", &pid.to_string()])
            .args(PROCESS_COLUMNS),
    )?;
    if !output.status.success() {
        if output.status.code() == Some(1) && output.stdout.is_empty() {
            return Ok(None);
        }
        return Err(eyre!("Cannot inspect process {pid}"));
    }
    let entry = parse_process_line(&String::from_utf8(output.stdout)?)
        .filter(|entry| entry.identity.pid == pid)
        .ok_or_else(|| eyre!("Cannot parse process {pid}"))?;
    Ok((!entry.zombie).then_some(entry.identity))
}

#[cfg(test)]
thread_local! {
    static PS_FAILURES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

fn run_ps(command: &mut Command) -> Result<Output> {
    #[cfg(test)]
    if PS_FAILURES.with(|failures| {
        let remaining = failures.get();
        failures.set(remaining.saturating_sub(1));
        remaining > 0
    }) {
        return Err(eyre!("injected ps failure"));
    }
    Ok(command.output()?)
}

const PROCESS_COLUMNS: [&str; 10] = [
    "-o", "pid=", "-o", "ppid=", "-o", "lstart=", "-o", "stat=", "-o", "command=",
];

fn snapshot() -> Result<Vec<ProcessEntry>> {
    let output = run_ps(
        Command::new("ps")
            .env("LC_ALL", "C")
            .arg("-axww")
            .args(PROCESS_COLUMNS),
    )?;
    if !output.status.success() {
        return Err(eyre!("Cannot list processes"));
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(parse_process_line)
        .collect())
}

fn chrome_process(record: &ChromeRecord) -> Result<Option<ProcessIdentity>> {
    if let Some(chrome) = &record.chrome {
        return inspect(chrome.pid);
    }
    let output = run_ps(Command::new("ps").args(["-axww", "-o", "pid=", "-o", "command="]))?;
    if !output.status.success() {
        return Err(eyre!("Cannot find pending Chrome"));
    }
    for line in String::from_utf8(output.stdout)?.lines() {
        let line = line.trim_start();
        let Some((pid, command)) = line.split_once(char::is_whitespace) else {
            continue;
        };
        if !command.contains(&record.profile) {
            continue;
        }
        if let Some(process) = inspect(pid.parse()?)? {
            if recorded_chrome_matches(record, Some(&process)) {
                return Ok(Some(process));
            }
        }
    }
    Ok(None)
}

fn write_record(path: &Path, record: &ChromeRecord) -> Result<()> {
    let mut staged = tempfile::NamedTempFile::new_in(
        path.parent()
            .ok_or_else(|| eyre!("Missing record directory"))?,
    )?;
    serde_json::to_writer(&mut staged, record)?;
    staged.as_file_mut().sync_all()?;
    staged.persist(path).map_err(|error| eyre!(error))?;
    Ok(())
}

impl LaunchGuard {
    pub(crate) fn prepare() -> Result<Self> {
        sweep()?;
        let directory = directory()?;
        std::fs::create_dir_all(&directory)?;
        let profile = tempfile::Builder::new()
            .prefix("profile-")
            .tempdir_in(&directory)?
            .keep();
        let record = directory.join(format!(
            "{}.json",
            profile
                .file_name()
                .ok_or_else(|| eyre!("Missing profile name"))?
                .to_string_lossy()
        ));
        let guard = Self {
            record,
            profile,
            armed: true,
        };
        let owner =
            inspect(std::process::id())?.ok_or_else(|| eyre!("Cannot identify Chrome owner"))?;
        write_record(
            &guard.record,
            &ChromeRecord {
                owner,
                chrome: None,
                profile: guard
                    .profile
                    .to_str()
                    .ok_or_else(|| eyre!("Chrome profile is not UTF-8"))?
                    .into(),
            },
        )?;
        let mut child = Command::new(std::env::current_exe()?)
            .arg("chrome-reaper")
            .arg("--record")
            .arg(&guard.record)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(guard)
    }

    pub(crate) fn launched(mut self, pid: u32) -> Result<()> {
        let mut record: ChromeRecord = serde_json::from_slice(&std::fs::read(&self.record)?)?;
        let chrome = inspect(pid)?.ok_or_else(|| eyre!("Launched Chrome disappeared"))?;
        if !recorded_chrome_matches(&record, Some(&chrome)) {
            return Err(eyre!("Launched Chrome identity mismatch"));
        }
        record.chrome = Some(chrome);
        write_record(&self.record, &record)?;
        self.armed = false;
        Ok(())
    }
}

impl Drop for LaunchGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = std::fs::remove_file(&self.record);
            let _ = std::fs::remove_dir_all(&self.profile);
        }
    }
}

pub(crate) fn signal(process: &ProcessIdentity, name: &str) -> Result<()> {
    if inspect(process.pid)?.as_ref() == Some(process) {
        let output = Command::new("kill")
            .args([name, &process.pid.to_string()])
            .output()?;
        if !output.status.success() && inspect(process.pid)?.is_some() {
            return Err(eyre!("Cannot signal Chrome process {}", process.pid));
        }
    }
    Ok(())
}

pub(crate) fn process_tree(chrome: &ProcessIdentity) -> Result<Vec<ProcessIdentity>> {
    Ok(mcptools_core::chrome::process_tree(chrome, &snapshot()?))
}

fn signal_running(processes: &[ProcessIdentity], name: &str) -> Result<()> {
    let table = snapshot()?;
    let targets: Vec<String> = processes
        .iter()
        .rev()
        .filter(|process| is_running(&table, process))
        .map(|process| process.pid.to_string())
        .collect();
    if targets.is_empty() {
        return Ok(());
    }
    if !Command::new("kill")
        .arg(name)
        .args(&targets)
        .output()?
        .status
        .success()
    {
        for process in processes.iter().rev() {
            signal(process, name)?;
        }
    }
    Ok(())
}

fn terminate_tree(record: &ChromeRecord, chrome: &ProcessIdentity) -> Result<()> {
    let processes = process_tree(chrome)?;
    if !orphaned_and_ours(
        record,
        inspect(record.owner.pid)?.as_ref(),
        inspect(chrome.pid)?.as_ref(),
    ) {
        return Ok(());
    }
    signal(chrome, "-TERM")?;
    let deadline = Instant::now() + Duration::from_millis(500);
    while Instant::now() < deadline && inspect(chrome.pid)?.as_ref() == Some(chrome) {
        std::thread::sleep(Duration::from_millis(25));
    }
    signal_running(&processes, "-TERM")?;
    std::thread::sleep(Duration::from_millis(100));
    signal_running(&processes, "-KILL")
}

fn remove_record(path: &Path, record: &ChromeRecord) -> Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let profile = Path::new(&record.profile);
    if profile.parent() == Some(directory()?.as_path())
        && profile
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with("profile-"))
        && std::fs::symlink_metadata(profile)
            .is_ok_and(|metadata| metadata.is_dir() && !metadata.is_symlink())
    {
        std::fs::remove_dir_all(profile)?;
    }
    Ok(())
}

fn load_record(path: &Path) -> Result<Option<ChromeRecord>> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    Ok(Some(serde_json::from_slice(&bytes)?))
}

fn check(path: &Path) -> Result<bool> {
    match load_record(path)? {
        Some(record) => check_record(path, &record),
        None => Ok(true),
    }
}

fn check_record(path: &Path, record: &ChromeRecord) -> Result<bool> {
    let owner = inspect(record.owner.pid)?;
    let chrome = chrome_process(record)?;
    if orphaned_and_ours(record, owner.as_ref(), chrome.as_ref()) {
        terminate_tree(
            record,
            chrome.as_ref().ok_or_else(|| eyre!("Missing orphan"))?,
        )?;
        remove_record(path, record)?;
        return Ok(true);
    }
    if chrome.is_none() && (record.chrome.is_some() || owner.as_ref() != Some(&record.owner)) {
        remove_record(path, record)?;
        return Ok(true);
    }
    Ok(chrome.is_some() && !recorded_chrome_matches(record, chrome.as_ref()))
}

const LOG_NAME: &str = "chrome-reaper.log";

fn log_event(directory: &Path, chrome_pid: Option<u32>, message: &str) {
    let unix_seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs() as i64);
    let line = reaper_log_line(unix_seconds, std::process::id(), chrome_pid, message);
    let path = directory.join(LOG_NAME);
    let length = std::fs::metadata(&path).map_or(0, |metadata| metadata.len());
    if reaper_log_needs_rotation(length, line.len(), REAPER_LOG_CAP_BYTES) {
        let _ = std::fs::rename(&path, directory.join(format!("{LOG_NAME}.1")));
    }
    let _ = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|mut file| std::io::Write::write_all(&mut file, line.as_bytes()));
}

pub(crate) fn sweep() -> Result<()> {
    sweep_directory(&directory()?)
}

fn sweep_directory(directory: &Path) -> Result<()> {
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    for entry in entries {
        let entry = entry?;
        if entry.file_type()?.is_file() && entry.path().extension().is_some_and(|ext| ext == "json")
        {
            if let Err(error) = check(&entry.path()) {
                std::eprintln!("Chrome startup sweep: {error}");
                let chrome_pid = load_record(&entry.path())
                    .ok()
                    .flatten()
                    .and_then(|record| record.chrome.map(|chrome| chrome.pid));
                log_event(
                    directory,
                    chrome_pid,
                    &format!(
                        "startup sweep failed for {}: {error}",
                        entry.path().display()
                    ),
                );
            }
        }
    }
    Ok(())
}

pub(crate) fn run(app: App) -> Result<()> {
    drive(&app.record, Duration::from_millis(500))
}

fn drive(path: &Path, interval: Duration) -> Result<()> {
    let directory = path.parent().unwrap_or_else(|| Path::new("."));
    let mut consecutive = 0;
    loop {
        let mut chrome_pid = None;
        let (failure, error) = match load_record(path) {
            Ok(None) => return Ok(()),
            Ok(Some(record)) => {
                chrome_pid = record.chrome.as_ref().map(|chrome| chrome.pid);
                match check_record(path, &record) {
                    Ok(true) => return Ok(()),
                    Ok(false) => {
                        consecutive = 0;
                        std::thread::sleep(interval);
                        continue;
                    }
                    Err(error) => (CheckFailure::Transient, error),
                }
            }
            Err(error) => (CheckFailure::Fatal, error),
        };
        match retry_after(failure, consecutive) {
            Retry::Again { consecutive: next } => {
                log_event(
                    directory,
                    chrome_pid,
                    &format!(
                        "check failed ({next}/{MAX_CONSECUTIVE_CHECK_ERRORS}), retrying: {error}"
                    ),
                );
                consecutive = next;
                std::thread::sleep(interval);
            }
            Retry::GiveUp => {
                let message = match failure {
                    CheckFailure::Fatal => format!("fatal, exiting: {error}"),
                    CheckFailure::Transient => {
                        format!("giving up after {MAX_CONSECUTIVE_CHECK_ERRORS} consecutive failures: {error}")
                    }
                };
                log_event(directory, chrome_pid, &message);
                return Err(error);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcptools_core::chrome::MAX_CONSECUTIVE_CHECK_ERRORS;

    const TICK: Duration = Duration::from_millis(1);

    struct Kill(std::process::Child);

    impl Drop for Kill {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn dead_owner() -> ProcessIdentity {
        let mut owner = Command::new("sleep").arg("30").spawn().unwrap();
        let identity = inspect(owner.id()).unwrap().unwrap();
        owner.kill().unwrap();
        owner.wait().unwrap();
        identity
    }

    fn orphan(directory: &Path) -> (PathBuf, Kill, ChromeRecord) {
        let profile = directory.join("profile-test");
        let browser = Kill(
            Command::new("perl")
                .args(["-e", "sleep 30", "--"])
                .arg(format!("--user-data-dir={}", profile.display()))
                .args(["--remote-debugging-port=0", "--headless=new"])
                .spawn()
                .unwrap(),
        );
        let chrome = (0..200)
            .find_map(|_| {
                let found = inspect(browser.0.id()).unwrap();
                if found.is_none() {
                    std::thread::sleep(Duration::from_millis(5));
                }
                found
            })
            .unwrap();
        let record = ChromeRecord {
            owner: dead_owner(),
            chrome: Some(chrome),
            profile: profile.to_str().unwrap().into(),
        };
        let path = directory.join("orphan.json");
        std::fs::write(&path, serde_json::to_vec(&record).unwrap()).unwrap();
        (path, browser, record)
    }

    fn alive(record: &ChromeRecord) -> bool {
        inspect(record.chrome.as_ref().unwrap().pid)
            .unwrap()
            .as_ref()
            == record.chrome.as_ref()
    }

    #[test]
    fn reaper_survives_failed_ps_calls_and_reaps_orphan_when_ps_recovers() {
        let directory = tempfile::tempdir().unwrap();
        let (path, _browser, record) = orphan(directory.path());
        PS_FAILURES.with(|failures| failures.set(5));
        drive(&path, TICK).unwrap();
        assert!(!alive(&record), "orphan Chrome survived");
        assert!(!path.exists(), "record left behind");
    }

    #[test]
    fn reaper_gives_up_only_after_consecutive_ps_failures_reach_the_cap() {
        let directory = tempfile::tempdir().unwrap();
        let (path, _browser, record) = orphan(directory.path());
        PS_FAILURES.with(|failures| failures.set(u32::MAX));
        assert!(drive(&path, TICK).is_err());
        let remaining = PS_FAILURES.with(std::cell::Cell::get);
        assert_eq!(u32::MAX - remaining, MAX_CONSECUTIVE_CHECK_ERRORS);
        PS_FAILURES.with(|failures| failures.set(0));
        assert!(alive(&record));
    }

    #[test]
    fn reaper_counts_only_consecutive_failures() {
        let directory = tempfile::tempdir().unwrap();
        let (path, _browser, record) = orphan(directory.path());
        PS_FAILURES.with(|failures| failures.set(MAX_CONSECUTIVE_CHECK_ERRORS - 1));
        drive(&path, TICK).unwrap();
        assert!(!alive(&record));
    }

    #[test]
    fn reaper_stays_fatal_on_corrupt_record() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("bad.json");
        std::fs::write(&path, b"{").unwrap();
        assert!(drive(&path, TICK).is_err());
    }

    fn log_lines(directory: &Path) -> Vec<String> {
        std::fs::read_to_string(directory.join("chrome-reaper.log"))
            .unwrap_or_default()
            .lines()
            .map(String::from)
            .collect()
    }

    #[test]
    fn reaper_logs_each_retry_with_pids_and_message() {
        let directory = tempfile::tempdir().unwrap();
        let (path, _browser, record) = orphan(directory.path());
        PS_FAILURES.with(|failures| failures.set(3));
        drive(&path, TICK).unwrap();
        let lines = log_lines(directory.path());
        assert_eq!(lines.len(), 3);
        let chrome_pid = record.chrome.as_ref().unwrap().pid;
        for line in &lines {
            assert!(line.contains(&format!("reaper={}", std::process::id())));
            assert!(line.contains(&format!("chrome={chrome_pid}")));
            assert!(line.contains("retrying"));
            assert!(line.contains("injected ps failure"));
        }
    }

    #[test]
    fn reaper_logs_give_up_after_the_retry_lines() {
        let directory = tempfile::tempdir().unwrap();
        let (path, _browser, _record) = orphan(directory.path());
        PS_FAILURES.with(|failures| failures.set(u32::MAX));
        assert!(drive(&path, TICK).is_err());
        PS_FAILURES.with(|failures| failures.set(0));
        let lines = log_lines(directory.path());
        assert_eq!(lines.len(), MAX_CONSECUTIVE_CHECK_ERRORS as usize);
        let last = lines.last().unwrap();
        assert!(last.contains("giving up"));
        assert!(last.contains("injected ps failure"));
    }

    #[test]
    fn reaper_logs_fatal_corrupt_record() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("bad.json");
        std::fs::write(&path, b"{").unwrap();
        assert!(drive(&path, TICK).is_err());
        let lines = log_lines(directory.path());
        assert_eq!(lines.len(), 1);
        assert!(lines[0].contains("fatal"));
        assert!(lines[0].contains("chrome=-"));
    }

    #[test]
    fn reaper_still_reaps_when_log_path_is_unwritable() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::create_dir(directory.path().join("chrome-reaper.log")).unwrap();
        let (path, _browser, record) = orphan(directory.path());
        PS_FAILURES.with(|failures| failures.set(3));
        drive(&path, TICK).unwrap();
        assert!(!alive(&record), "orphan Chrome survived");
        assert!(!path.exists(), "record left behind");
    }

    #[test]
    fn sweep_logs_record_errors_to_the_directory_log() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join("bad.json"), b"{").unwrap();
        sweep_directory(directory.path()).unwrap();
        let lines = log_lines(directory.path());
        assert_eq!(lines.len(), 1);
        assert!(lines[0].contains("startup sweep failed"));
        assert!(lines[0].contains("bad.json"));
    }

    #[test]
    fn reaper_exits_when_record_is_gone() {
        let directory = tempfile::tempdir().unwrap();
        drive(&directory.path().join("missing.json"), TICK).unwrap();
    }
}
