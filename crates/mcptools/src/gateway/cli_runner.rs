use super::cli_shared::{CliOutput, CliRunContext};
use crate::path_facts::LivePathFacts;
use mcptools_core::cli::{
    check_file, is_redactable, parse_invocation, redact_cli_output, to_argv, CliFile, CliLimits,
    EnvName, InvocationError, OutputError, OutputMode, ProfileErrors, Reason, ReviewedProfile,
    ValueError, VersionArgs, MAX_TIMEOUT_SECS,
};
use mcptools_core::confine::{check_executable, AllowedRoots, ConfinedCwd};
use serde_json::Value;
use std::io;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::{Child, ChildStderr, ChildStdout, Command};
use tokio::signal::unix::{signal, Signal, SignalKind};
use tokio::sync::oneshot::{self, error::TryRecvError};
use tokio::sync::OwnedSemaphorePermit;
use tokio::task::JoinHandle;
use tokio::time::{sleep, sleep_until, timeout, timeout_at, Instant};

#[cfg(test)]
#[path = "cli_runner_tests.rs"]
mod tests;

const TERM_GRACE: Duration = Duration::from_millis(250);
const KILL_LIMIT: Duration = Duration::from_secs(2);
const KILL_AGAIN: Duration = Duration::from_millis(100);
const DROP_KILL_LIMIT: Duration = Duration::from_millis(25);
const DROP_KILL_AGAIN: Duration = Duration::from_millis(2);
const KILL_POLL: Duration = Duration::from_millis(1);
const DRAIN_LIMIT: Duration = Duration::from_secs(2);
const SETTLE_LIMIT: Duration = Duration::from_secs(5);
const VERSION_LIMIT: Duration = Duration::from_secs(5);
const READ_BYTES: usize = 8 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    #[error(transparent)]
    Profile(#[from] ProfileErrors),
    #[error("sandbox: {}", Reason::MissingSandbox)]
    MissingSandbox,
    #[error("executable: {0}")]
    Executable(ValueError),
}

#[derive(Debug, thiserror::Error)]
pub enum CliError {
    #[error(transparent)]
    Input(#[from] InvocationError),
    #[error(
        "the host variable `{0}` must be text without control characters or surrounding spaces"
    )]
    UnusableCredential(EnvName),
    #[error("the program file enables no command")]
    NoCommand,
    #[error("the host variable `{0}` must be set to run this program")]
    MissingVariable(EnvName),
    #[error("no time was left to start the program")]
    Expired,
    #[error("the program timed out and was stopped")]
    TimedOut,
    #[error("the call was cancelled")]
    Cancelled,
    #[error("the program printed more than {0} bytes")]
    OutputLimit(usize),
    #[error("a process left behind by the program kept its output open")]
    OutputHeldOpen,
    #[error("the program was stopped by signal {signal}")]
    Signalled { signal: i32, stderr: String },
    #[error(transparent)]
    Output(#[from] OutputError),
    #[error("the program failed with exit code {exit_code}: {error}")]
    UnreadableExit {
        exit_code: i32,
        stderr: Option<String>,
        error: OutputError,
    },
    #[error("could not {action} the program: {detail}")]
    Host {
        action: &'static str,
        detail: String,
    },
    #[error("the program is still being cleaned up")]
    StillStopping,
    #[error("the program's supervisor failed")]
    Supervisor,
}

#[derive(Debug)]
pub struct LoadedCli {
    executable: PathBuf,
    pub profiles: Vec<ReviewedProfile>,
    roots: AllowedRoots,
    cwd: ConfinedCwd,
    limits: CliLimits,
    version_args: VersionArgs,
    inherit_env: Vec<EnvName>,
}

impl LoadedCli {
    pub fn new(file: &CliFile, executable: &Path) -> Result<Self, LoadError> {
        let checked = check_file(file, &LivePathFacts)?;
        let (Some(sandbox), Some((roots, cwd))) = (file.sandbox(), checked.sandbox) else {
            return Err(LoadError::MissingSandbox);
        };
        let executable = check_executable(&roots, executable, &LivePathFacts)
            .map_err(|error| LoadError::Executable(ValueError::Path(error)))?;
        Ok(Self {
            executable,
            profiles: checked.profiles,
            roots,
            cwd,
            limits: sandbox.limits(),
            version_args: file.version_args().clone(),
            inherit_env: sandbox.inherit_env.clone(),
        })
    }
}

pub async fn run_cli(
    program: &LoadedCli,
    profile: &ReviewedProfile,
    input: &Value,
    run: Option<&CliRunContext>,
) -> Result<CliOutput, CliError> {
    let permit = match run {
        Some(run) => Some(
            timeout_at(run.deadline, Arc::clone(&run.slots).acquire_owned())
                .await
                .map_err(|_| CliError::Expired)?
                .map_err(|_| CliError::Cancelled)?,
        ),
        None => None,
    };
    if run.is_some_and(|run| Instant::now() >= run.deadline) {
        return Err(CliError::Expired);
    }
    let deadline = call_deadline(program.limits.timeout, run, Instant::now());
    let cap = run.map_or(program.limits.output_bytes, |run| {
        run.output_bytes.min(program.limits.output_bytes)
    });
    let invocation =
        parse_invocation(profile, input, &program.roots, &program.cwd, &LivePathFacts)?;
    let credentials = read_credentials(profile)?;
    let mut command = clean_command(program, profile)?;
    command.args(to_argv(&invocation).into_iter().skip(1)).envs(
        credentials
            .iter()
            .map(|(name, value)| (name.as_str(), value)),
    );
    let secrets: Vec<String> = credentials.into_iter().map(|(_, value)| value).collect();
    let mode = &profile.command().output;
    launch(program, command, mode, &secrets, deadline, cap, permit).await
}

fn clean_command(program: &LoadedCli, profile: &ReviewedProfile) -> Result<Command, CliError> {
    let mut command = Command::new(&program.executable);
    command.env_clear();
    for name in &program.inherit_env {
        let value = std::env::var_os(name.as_str())
            .filter(|value| !value.is_empty())
            .ok_or_else(|| CliError::MissingVariable(name.clone()))?;
        command.env(name.as_str(), value);
    }
    command.envs(profile.static_env().iter().copied());
    Ok(command)
}

pub async fn read_version(program: &LoadedCli) -> Result<String, CliError> {
    let profile = program.profiles.first().ok_or(CliError::NoCommand)?;
    let mut command = clean_command(program, profile)?;
    command.args(program.version_args.as_slice());
    let limit = VERSION_LIMIT.min(program.limits.timeout);
    let deadline = call_deadline(limit, None, Instant::now());
    let cap = program.limits.output_bytes;
    let output = launch(
        program,
        command,
        &OutputMode::Text,
        &[],
        deadline,
        cap,
        None,
    )
    .await?;
    Ok(if output.stdout.trim().is_empty() {
        output.stderr
    } else {
        output.stdout
    })
}

async fn launch(
    program: &LoadedCli,
    mut command: Command,
    mode: &OutputMode,
    secrets: &[String],
    deadline: Instant,
    cap: usize,
    permit: Option<OwnedSemaphorePermit>,
) -> Result<CliOutput, CliError> {
    command
        .current_dir(program.cwd.as_path())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    let (_cancel_on_drop, cancelled) = oneshot::channel();
    let supervisor = tokio::spawn(supervise(command, deadline, cap, cancelled, permit));
    let finished = settled(supervisor, deadline).await?;
    settle(mode, finished, secrets, cap)
}

fn call_deadline(limit: Duration, run: Option<&CliRunContext>, now: Instant) -> Instant {
    let own = now + limit.min(crate::tool_timeout(MAX_TIMEOUT_SECS));
    run.map_or(own, |run| run.deadline.min(own))
}

fn drain_deadline(deadline: Instant, now: Instant) -> Instant {
    deadline.min(now + DRAIN_LIMIT)
}

async fn settled<T>(supervisor: JoinHandle<T>, deadline: Instant) -> Result<T, CliError> {
    timeout_at(deadline + SETTLE_LIMIT, supervisor)
        .await
        .map_err(|_| CliError::StillStopping)?
        .map_err(|_| CliError::Supervisor)
}

fn read_credentials(profile: &ReviewedProfile) -> Result<Vec<(EnvName, String)>, CliError> {
    profile
        .command()
        .env_from
        .iter()
        .map(|(child, host)| {
            std::env::var(host.as_str())
                .ok()
                .filter(|value| is_redactable(value))
                .map(|value| (child.clone(), value))
                .ok_or_else(|| CliError::UnusableCredential(host.clone()))
        })
        .collect()
}

fn settle(
    mode: &OutputMode,
    finished: Result<Finished, CliError>,
    secrets: &[String],
    cap: usize,
) -> Result<CliOutput, CliError> {
    let finished = match finished {
        Ok(finished) => finished,
        Err(CliError::Host { action, detail }) => {
            let clean = redact_cli_output(&OutputMode::Text, b"", b"", Some(&detail), secrets)?;
            return Err(CliError::Host {
                action,
                detail: clean.error.unwrap_or_default(),
            });
        }
        Err(error) => return Err(error),
    };
    let exit_code = finished.status.code();
    let (mode, stdout) = match exit_code {
        Some(_) => (mode, finished.stdout.as_slice()),
        None => (&OutputMode::Text, &b""[..]),
    };
    let clean = match redact_cli_output(mode, stdout, &finished.stderr, None, secrets) {
        Ok(clean) => clean,
        Err(error) => return Err(unreadable(error, exit_code, &finished.stderr, secrets, cap)),
    };
    if clean.stdout.len() + clean.stderr.len() > cap {
        return Err(CliError::OutputLimit(cap));
    }
    match exit_code {
        Some(exit_code) => Ok(CliOutput {
            exit_code,
            stdout: clean.stdout,
            stderr: clean.stderr,
        }),
        None => Err(CliError::Signalled {
            signal: finished.status.signal().unwrap_or_default(),
            stderr: clean.stderr,
        }),
    }
}

fn unreadable(
    error: OutputError,
    exit_code: Option<i32>,
    stderr: &[u8],
    secrets: &[String],
    cap: usize,
) -> CliError {
    let Some(exit_code) = exit_code.filter(|code| *code != 0) else {
        return error.into();
    };
    let stderr = redact_cli_output(&OutputMode::Text, b"", stderr, None, secrets)
        .ok()
        .map(|clean| clean.stderr);
    if stderr.as_ref().is_some_and(|stderr| stderr.len() > cap) {
        return CliError::OutputLimit(cap);
    }
    CliError::UnreadableExit {
        exit_code,
        stderr,
        error,
    }
}

struct Finished {
    status: ExitStatus,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

fn host_error(action: &'static str) -> impl Fn(io::Error) -> CliError {
    move |error| CliError::Host {
        action,
        detail: error.to_string(),
    }
}

async fn supervise(
    command: Command,
    deadline: Instant,
    cap: usize,
    cancelled: oneshot::Receiver<()>,
    permit: Option<OwnedSemaphorePermit>,
) -> Result<Finished, CliError> {
    let finished = run_group(command, deadline, cap, cancelled).await;
    drop(permit);
    finished
}

async fn run_group(
    mut command: Command,
    deadline: Instant,
    cap: usize,
    mut cancelled: oneshot::Receiver<()>,
) -> Result<Finished, CliError> {
    let mut exits = signal(SignalKind::child()).map_err(host_error("watch"))?;
    if cancelled.try_recv() != Err(TryRecvError::Empty) {
        return Err(CliError::Cancelled);
    }
    if Instant::now() >= deadline {
        return Err(CliError::Expired);
    }
    let mut leader = command.spawn().map_err(host_error("start"))?;
    let mut pipes = Pipes {
        stdout: Pipe::new(leader.stdout.take()),
        stderr: Pipe::new(leader.stderr.take()),
        cap,
    };
    let mut group = Group::new(leader)?;
    let watched = loop {
        match group.leader_exited() {
            Ok(true) => break Ok(()),
            Ok(false) => {}
            Err(error) => break Err(host_error("watch")(error)),
        }
        tokio::select! {
            _ = exits.recv() => {}
            _ = &mut cancelled => break Err(CliError::Cancelled),
            () = sleep_until(deadline) => break Err(CliError::TimedOut),
            drained = pipes.drain(), if pipes.are_open() => {
                if let Err(error) = drained {
                    break Err(error);
                }
            }
        }
    };
    if let Err(error) = watched {
        let killed = group.terminate(&mut exits, TERM_GRACE).await;
        drop(pipes);
        group.reap().await?;
        return Err(killed.err().unwrap_or(error));
    }
    let killed = group.kill().await;
    let status = group.reap().await?;
    killed.map_err(host_error("stop"))?;
    let drain_deadline = drain_deadline(deadline, Instant::now());
    tokio::select! {
        biased;
        drained = pipes.drain() => drained?,
        _ = &mut cancelled => return Err(CliError::Cancelled),
        () = sleep_until(drain_deadline) => return Err(CliError::OutputHeldOpen),
    }
    Ok(Finished {
        status,
        stdout: pipes.stdout.bytes,
        stderr: pipes.stderr.bytes,
    })
}

fn group_is_gone(error: &io::Error, leader_exited: bool) -> bool {
    match error.raw_os_error() {
        Some(libc::ESRCH) => true,
        Some(libc::EPERM) => cfg!(target_os = "macos") && leader_exited,
        _ => false,
    }
}

struct Group {
    leader: Child,
    id: libc::pid_t,
    may_signal: bool,
}

impl Group {
    fn new(leader: Child) -> Result<Self, CliError> {
        let id = leader
            .id()
            .and_then(|id| libc::pid_t::try_from(id).ok())
            .ok_or(CliError::Supervisor)?;
        Ok(Self {
            leader,
            id,
            may_signal: true,
        })
    }

    fn leader_exited(&self) -> io::Result<bool> {
        let mut info = std::mem::MaybeUninit::<libc::siginfo_t>::zeroed();
        let found = unsafe {
            libc::waitid(
                libc::P_PID,
                self.id as libc::id_t,
                info.as_mut_ptr(),
                libc::WEXITED | libc::WNOWAIT | libc::WNOHANG,
            )
        };
        if found != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(unsafe { info.assume_init() }.si_signo != 0)
    }

    fn send(&self, signal: libc::c_int) -> io::Result<()> {
        #[cfg(test)]
        {
            tests::record(tests::Event::Signal(signal));
            tests::refuse(signal)?;
            if tests::swallow(signal) {
                return Ok(());
            }
        }
        if unsafe { libc::killpg(self.id, signal) } == 0 {
            return Ok(());
        }
        Err(io::Error::last_os_error())
    }

    fn signal(&self, signal: libc::c_int) -> io::Result<()> {
        self.send(signal).or_else(|error| self.unless_gone(error))
    }

    fn unless_gone(&self, error: io::Error) -> io::Result<()> {
        let leader_exited = matches!(self.leader_exited(), Ok(true));
        if group_is_gone(&error, leader_exited) {
            return Ok(());
        }
        Err(error)
    }

    async fn terminate(&self, exits: &mut Signal, grace: Duration) -> Result<(), CliError> {
        let asked = self.signal(libc::SIGTERM);
        let _ = timeout(grace, async {
            while matches!(self.leader_exited(), Ok(false)) {
                exits.recv().await;
            }
        })
        .await;
        let asked = asked.or_else(|error| self.unless_gone(error));
        let killed = self.kill().await;
        asked.and(killed).map_err(host_error("stop"))
    }

    async fn kill(&self) -> io::Result<()> {
        let mut hunt = Hunt::new(KILL_LIMIT, KILL_AGAIN);
        while !hunt.is_over(self)? {
            sleep(KILL_POLL).await;
        }
        Ok(())
    }

    fn kill_blocking(&self) -> io::Result<()> {
        let mut hunt = Hunt::new(DROP_KILL_LIMIT, DROP_KILL_AGAIN);
        while !hunt.is_over(self)? {
            std::thread::sleep(KILL_POLL);
        }
        Ok(())
    }

    fn is_dead(&self) -> io::Result<bool> {
        Ok(!has_running_member(self.id)? && !has_running_member(self.id)?)
    }

    async fn reap(&mut self) -> Result<ExitStatus, CliError> {
        self.may_signal = false;
        let status = self.leader.wait().await.map_err(host_error("reap"))?;
        #[cfg(test)]
        tests::record(tests::Event::Reaped);
        Ok(status)
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        if self.may_signal {
            if let Err(error) = self.kill_blocking() {
                std::eprintln!("could not stop program group {}: {error}", self.id);
            }
        }
    }
}

struct Hunt {
    ends: Instant,
    next_kill: Instant,
    kill_again: Duration,
}

impl Hunt {
    fn new(limit: Duration, kill_again: Duration) -> Self {
        let now = Instant::now();
        Self {
            ends: now + limit,
            next_kill: now,
            kill_again,
        }
    }

    fn is_over(&mut self, group: &Group) -> io::Result<bool> {
        let now = Instant::now();
        let last_try = now >= self.ends;
        let mut sent = Ok(());
        if last_try || now >= self.next_kill {
            sent = group.send(libc::SIGKILL);
            self.next_kill = now + self.kill_again;
        }
        if group.is_dead()? {
            return Ok(true);
        }
        if last_try {
            sent?;
            return Err(io::Error::other("a process in its group is still running"));
        }
        Ok(false)
    }
}

#[cfg(target_os = "macos")]
fn has_running_member(group: libc::pid_t) -> io::Result<bool> {
    let mut members: Vec<libc::pid_t> = vec![0; 64];
    loop {
        let bytes = libc::c_int::try_from(std::mem::size_of_val(members.as_slice()))
            .map_err(io::Error::other)?;
        let count = unsafe { libc::proc_listpgrppids(group, members.as_mut_ptr().cast(), bytes) };
        let count = usize::try_from(count).unwrap_or_default();
        if count == 0 {
            let error = io::Error::last_os_error();
            return match error.raw_os_error() {
                Some(libc::EPERM) => Ok(unsafe { libc::killpg(group, 0) } == 0),
                _ => Err(error),
            };
        }
        if count < members.len() {
            members.truncate(count);
            return Ok(members.into_iter().any(is_running));
        }
        members.resize(members.len() * 2, 0);
    }
}

#[cfg(target_os = "macos")]
fn is_running(pid: libc::pid_t) -> bool {
    const SIZE: libc::c_int = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::zeroed();
    let filled = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            SIZE,
        )
    };
    if filled <= 0 {
        return io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH);
    }
    unsafe { info.assume_init() }.pbi_status != libc::SZOMB
}

#[cfg(not(target_os = "macos"))]
fn has_running_member(group: libc::pid_t) -> io::Result<bool> {
    std::fs::metadata(format!("/proc/{group}/stat"))?;
    for entry in std::fs::read_dir("/proc")? {
        let entry = entry?;
        if !entry.file_name().as_encoded_bytes()[0].is_ascii_digit() {
            continue;
        }
        match std::fs::read(entry.path().join("stat")) {
            Ok(stat) if stat_is_running_member(&String::from_utf8_lossy(&stat), group) => {
                return Ok(true)
            }
            Ok(_) => {}
            Err(error) if is_out_of_reach(&error) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(false)
}

#[cfg(not(target_os = "macos"))]
fn is_out_of_reach(error: &io::Error) -> bool {
    matches!(
        error.raw_os_error(),
        Some(libc::ENOENT | libc::ESRCH | libc::EACCES | libc::EPERM)
    )
}

#[cfg(any(test, not(target_os = "macos")))]
fn stat_is_running_member(stat: &str, group: libc::pid_t) -> bool {
    let Some((_, fields)) = stat.rsplit_once(')') else {
        return false;
    };
    let mut fields = fields.split_ascii_whitespace();
    let state = fields.next();
    let member_of = fields.nth(1).and_then(|id| id.parse().ok());
    member_of == Some(group) && !matches!(state, Some("Z" | "X"))
}

struct Pipe<R> {
    source: Option<R>,
    bytes: Vec<u8>,
}

impl<R: AsyncRead + Unpin> Pipe<R> {
    fn new(source: Option<R>) -> Self {
        Self {
            source,
            bytes: Vec::new(),
        }
    }

    async fn fill(&mut self, room: usize) -> io::Result<usize> {
        let Some(source) = &mut self.source else {
            return std::future::pending().await;
        };
        let mut buffer = [0; READ_BYTES];
        let limit = READ_BYTES.min(room.saturating_add(1));
        let count = source.read(&mut buffer[..limit]).await?;
        if count == 0 {
            self.source = None;
        }
        self.bytes.extend_from_slice(&buffer[..count.min(room)]);
        Ok(count)
    }
}

struct Pipes {
    stdout: Pipe<ChildStdout>,
    stderr: Pipe<ChildStderr>,
    cap: usize,
}

impl Pipes {
    fn are_open(&self) -> bool {
        self.stdout.source.is_some() || self.stderr.source.is_some()
    }

    async fn drain(&mut self) -> Result<(), CliError> {
        while self.are_open() {
            let room = self.cap - self.stdout.bytes.len() - self.stderr.bytes.len();
            let count = tokio::select! {
                read = self.stdout.fill(room) => read,
                read = self.stderr.fill(room) => read,
            }
            .map_err(host_error("read"))?;
            if count > room {
                return Err(CliError::OutputLimit(self.cap));
            }
        }
        Ok(())
    }
}
