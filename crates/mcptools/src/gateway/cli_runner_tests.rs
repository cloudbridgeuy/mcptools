use super::super::cli_shared::SLOTS_PER_EXECUTE;
use super::*;
use mcptools_core::cli::OutputStream;
use serde_json::json;
use std::os::unix::fs::PermissionsExt;
use std::sync::{mpsc, Mutex};
use tempfile::TempDir;

const PATIENCE: Duration = Duration::from_secs(25);
static EVENTS: Mutex<Vec<Event>> = Mutex::new(Vec::new());
static REFUSED: Mutex<Vec<i32>> = Mutex::new(Vec::new());
static KILLS_TO_SWALLOW: Mutex<usize> = Mutex::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Event {
    Signal(i32),
    Reaped,
}

pub(super) fn record(event: Event) {
    EVENTS.lock().unwrap().push(event);
}

pub(super) fn refuse(signal: i32) -> io::Result<()> {
    if REFUSED.lock().unwrap().contains(&signal) {
        return Err(io::Error::from_raw_os_error(libc::EPERM));
    }
    Ok(())
}

pub(super) fn swallow(signal: i32) -> bool {
    let mut left = KILLS_TO_SWALLOW.lock().unwrap();
    let swallowed = signal == libc::SIGKILL && *left > 0;
    *left -= usize::from(swallowed);
    swallowed
}

const GH_ENV: &str = r#"env_from = { GH_TOKEN = "MCPTOOLS_TEST_GH_TOKEN" }"#;

struct Host {
    dir: TempDir,
}

impl Host {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("root")).unwrap();
        std::fs::create_dir(dir.path().join("bin")).unwrap();
        Self { dir }
    }

    fn root(&self, name: &str) -> PathBuf {
        self.dir.path().join("root").join(name)
    }

    fn load(&self, binary: &str, body: &str, executable: &Path) -> Result<LoadedCli, LoadError> {
        let command = format!("[commands.{binary}]\nexposure = \"read_only\"\n{body}\n");
        self.load_commands(binary, &command, executable)
    }

    fn load_commands(
        &self,
        binary: &str,
        commands: &str,
        executable: &Path,
    ) -> Result<LoadedCli, LoadError> {
        let root = self.dir.path().join("root");
        let root = root.display();
        let file = CliFile::from_toml(&format!(
            "binary = \"{binary}\"\nversion = \"1\"\n[sandbox]\nallowed_roots = [\"{root}\"]\ncwd = \"{root}\"\n{commands}"
        ))
        .unwrap();
        LoadedCli::new(&file, executable)
    }

    fn rex(&self, command: &str, body: &str, script: &str) -> LoadedCli {
        let path = self.write("bin", "rex", &format!("#!/bin/sh\n{script}\n"));
        let command = format!("[commands.\"{command}\"]\nequals = [\"--autostart\"]\nfixed = [{{ flag = \"--autostart\", value = {{ choice = \"false\" }} }}]\n{body}\n");
        self.load_commands("rex", &command, &path).unwrap()
    }

    fn write(&self, folder: &str, name: &str, text: &str) -> PathBuf {
        let path = self.dir.path().join(folder).join(name);
        std::fs::write(&path, text).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn program(&self, binary: &str, body: &str, script: &str) -> LoadedCli {
        let path = self.write("bin", binary, &format!("#!/bin/sh\n{script}\n"));
        self.load(binary, body, &path).unwrap()
    }

    fn tool(&self, script: &str) -> LoadedCli {
        self.program("tool", "", script)
    }

    fn fifo(&self, name: &str) -> PathBuf {
        let path = self.root(name);
        let made = std::process::Command::new("mkfifo")
            .arg(&path)
            .status()
            .unwrap();
        assert!(made.success());
        path
    }

    fn holders_gone(&self, name: &str) -> mpsc::Receiver<()> {
        let path = self.fifo(name);
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            std::fs::read(path).unwrap();
            let _ = sender.send(());
        });
        receiver
    }
}

async fn until(what: &str, mut ready: impl FnMut() -> bool) {
    let limit = Instant::now() + PATIENCE;
    while !ready() {
        assert!(Instant::now() < limit, "never happened: {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn run_context(remaining: Duration) -> CliRunContext {
    CliRunContext::new(Instant::now() + remaining, usize::MAX)
}

async fn call(program: &LoadedCli) -> Result<CliOutput, CliError> {
    run_cli(program, &program.profiles[0], &json!({}), None).await
}

fn output(exit_code: i32, stdout: &str, stderr: &str) -> CliOutput {
    CliOutput {
        exit_code,
        stdout: stdout.into(),
        stderr: stderr.into(),
    }
}

fn set_token(value: &str) {
    std::env::set_var("MCPTOOLS_TEST_GH_TOKEN", value);
}

#[tokio::test]
async fn arguments_folder_and_input_are_exact() {
    let host = Host::new();
    let program = host.program(
        "tool",
        r#"no_subcommands = true
double_dash = true
equals = ["--text"]
fixed = [{ flag = "--quiet" }]
flags = [{ name = "--text", value = { name = "T", kind = "literal" } }]
args = [{ one = { name = "A", kind = "literal", arity = "many" } }]"#,
        "for a in \"$@\"; do printf '<%s>' \"$a\"; done\necho\n/bin/pwd -P\nif read line; then echo input; else echo closed; fi",
    );
    let input = json!({ "text": "-a b", "A": ["$(touch x); *", "", "-z"] });
    let found = run_cli(&program, &program.profiles[0], &input, None)
        .await
        .unwrap();
    let root = std::fs::canonicalize(host.root("")).unwrap();
    let expected = format!(
        "<--quiet><--text=-a b><--><$(touch x); *><><-z>\n{}\nclosed\n",
        root.display()
    );
    assert_eq!(found, output(0, &expected, ""));
    assert!(!host.root("x").exists());
}

#[tokio::test]
async fn the_child_sees_only_static_and_mapped_variables() {
    std::env::set_var("MCPTOOLS_TEST_CANARY", "canary");
    set_token("tok-1");
    let host = Host::new();
    let env = Path::new("/usr/bin/env");
    let plain = call(&host.load("tool", "", env).unwrap()).await.unwrap();
    assert_eq!(plain, output(0, "LC_ALL=C\n", ""));
    let gh = call(&host.load("gh", GH_ENV, env).unwrap()).await.unwrap();
    let mut lines: Vec<&str> = gh.stdout.lines().collect();
    lines.sort_unstable();
    assert_eq!(
        lines,
        ["GH_PROMPT_DISABLED=1", "GH_TOKEN=[redacted]", "LC_ALL=C"]
    );
}

#[tokio::test]
async fn a_missing_or_unsafe_credential_never_starts_the_program() {
    let host = Host::new();
    let program = host.program("gh", GH_ENV, "echo > started");
    std::env::remove_var("MCPTOOLS_TEST_GH_TOKEN");
    let missing = call(&program).await;
    let mut refused = vec![missing];
    for value in ["", " \t", " tok-1", "tok-1\n", "tok\u{1}1", "tok\t1"] {
        set_token(value);
        refused.push(call(&program).await);
    }
    for result in refused {
        let error = result.unwrap_err();
        assert!(!format!("{error} {error:?}").contains("tok"));
        assert!(
            matches!(error, CliError::UnusableCredential(_)),
            "{error:?}"
        );
        assert!(error.to_string().contains("MCPTOOLS_TEST_GH_TOKEN"));
    }
    assert!(!host.root("started").exists());
    set_token("tok-1");
    assert_eq!(call(&program).await.unwrap(), output(0, "", ""));
    assert!(host.root("started").exists());
}

#[tokio::test]
async fn invalid_input_never_starts_the_program() {
    let host = Host::new();
    let program = host.tool("echo > started");
    let result = run_cli(&program, &program.profiles[0], &json!({ "x": 1 }), None).await;
    assert!(matches!(result, Err(CliError::Input(_))), "{result:?}");
    assert!(!host.root("started").exists());
}

#[test]
fn an_executable_inside_a_root_is_refused() {
    let host = Host::new();
    let inside = host.write("root", "tool", "#!/bin/sh\n");
    let link = host.dir.path().join("bin/link");
    std::os::unix::fs::symlink(&inside, &link).unwrap();
    for path in [inside, link] {
        let error = host.load("tool", "", &path).unwrap_err();
        assert!(error.to_string().contains("inside an allowed root"));
    }
}

#[tokio::test]
async fn both_pipes_share_one_exact_byte_cap() {
    let host = Host::new();
    let mut program = host.tool(
        "/usr/bin/head -c 100000 /dev/zero | /usr/bin/tr '\\0' e >&2\n/usr/bin/head -c 100000 /dev/zero | /usr/bin/tr '\\0' o",
    );
    program.limits.output_bytes = 200_000;
    let full = call(&program).await.unwrap();
    assert_eq!(full, output(0, &"o".repeat(100_000), &"e".repeat(100_000)));
    program.limits.output_bytes = 199_999;
    let over = call(&program).await;
    assert!(
        matches!(over, Err(CliError::OutputLimit(199_999))),
        "{over:?}"
    );
    program.limits.output_bytes = 200_000;
    let run = CliRunContext::new(Instant::now() + PATIENCE, 199_999);
    let over = run_cli(&program, &program.profiles[0], &json!({}), Some(&run)).await;
    assert!(
        matches!(over, Err(CliError::OutputLimit(199_999))),
        "{over:?}"
    );
    assert_eq!(run.slots.available_permits(), SLOTS_PER_EXECUTE);
}

#[tokio::test]
async fn redaction_may_not_grow_output_past_the_cap() {
    set_token("t");
    let host = Host::new();
    let mut program = host.program("gh", GH_ENV, "printf tttt");
    program.limits.output_bytes = 39;
    let grown = call(&program).await;
    assert!(matches!(grown, Err(CliError::OutputLimit(39))), "{grown:?}");
    program.limits.output_bytes = 40;
    let fits = call(&program).await.unwrap();
    assert_eq!(fits.stdout, "[redacted]".repeat(4));
}

#[tokio::test]
async fn a_fast_exit_keeps_every_byte() {
    let host = Host::new();
    let text = "x".repeat(16_000);
    let program = host.tool(&format!("printf %s {text}\nprintf %s {text} >&2"));
    for _ in 0..20 {
        assert_eq!(call(&program).await.unwrap(), output(0, &text, &text));
    }
}

#[tokio::test]
async fn a_helper_is_dead_after_success() {
    let host = Host::new();
    let gone = host.holders_gone("alive");
    let program = host.tool("exec 3>alive\n/bin/sleep 1000 &\necho done");
    assert_eq!(call(&program).await.unwrap(), output(0, "done\n", ""));
    until("helper death", || gone.try_recv().is_ok()).await;
}

#[tokio::test]
async fn a_group_that_ignores_term_is_dead_after_a_timeout() {
    for seconds in [1, 4, 16, 28] {
        let host = Host::new();
        let gone = host.holders_gone("alive");
        let mut program = host
            .tool("trap '' TERM\nexec 3>alive\n/bin/sleep 1000 &\necho > ready\n/bin/sleep 1000");
        program.limits.timeout = Duration::from_secs(seconds);
        let run = run_context(Duration::from_secs(600));
        let result = run_cli(&program, &program.profiles[0], &json!({}), Some(&run)).await;
        assert!(matches!(result, Err(CliError::TimedOut)), "{result:?}");
        assert_eq!(run.slots.available_permits(), SLOTS_PER_EXECUTE);
        if host.root("ready").exists() {
            until("group death", || gone.try_recv().is_ok()).await;
            return;
        }
    }
    panic!("the program never got ready");
}

#[tokio::test]
async fn endless_output_stops_the_whole_group() {
    let host = Host::new();
    let gone = host.holders_gone("alive");
    let program = host.tool("exec 3>alive\n/bin/sleep 1000 &\nwhile :; do echo filler; done");
    let result = call(&program).await;
    assert!(
        matches!(result, Err(CliError::OutputLimit(_))),
        "{result:?}"
    );
    until("group death", || gone.try_recv().is_ok()).await;
}

#[tokio::test]
async fn an_escaped_descendant_cannot_hold_the_call_open() {
    let host = Host::new();
    let hold = host.fifo("hold");
    let _release = std::fs::File::options()
        .read(true)
        .write(true)
        .open(&hold)
        .unwrap();
    let path = host.write(
        "bin",
        "tool",
        r#"#!/usr/bin/perl
pipe(my $ready, my $escaped);
if (fork() == 0) {
    setpgrp(0, 0);
    close($escaped);
    open(my $hold, "<", "hold");
    readline($hold);
    exit;
}
close($escaped);
readline($ready);
print "partial";
"#,
    );
    let program = host.load("tool", "", &path).unwrap();
    let run = run_context(Duration::from_secs(600));
    let started = Instant::now();
    let result = run_cli(&program, &program.profiles[0], &json!({}), Some(&run)).await;
    assert!(
        matches!(result, Err(CliError::OutputHeldOpen)),
        "{result:?}"
    );
    assert!(started.elapsed() < PATIENCE);
    assert_eq!(run.slots.available_permits(), SLOTS_PER_EXECUTE);
}

#[tokio::test]
async fn a_fifth_call_waits_until_a_dropped_call_is_reaped() {
    let host = Host::new();
    let run = Arc::new(run_context(Duration::from_secs(600)));
    let mut calls = Vec::new();
    for index in 0..SLOTS_PER_EXECUTE {
        let program = host.program(
            &format!("tool{index}"),
            "",
            &format!("trap '' TERM\necho $$ > new.{index}\n/bin/mv new.{index} pid.{index}\n/bin/sleep 1000"),
        );
        let run = Arc::clone(&run);
        calls.push(tokio::spawn(async move {
            run_cli(&program, &program.profiles[0], &json!({}), Some(&run)).await
        }));
    }
    until("four programs running", || {
        (0..SLOTS_PER_EXECUTE).all(|index| host.root(&format!("pid.{index}")).exists())
    })
    .await;
    assert_eq!(run.slots.available_permits(), 0);
    let fifth = host.tool(
        "read pid < pid.0\nif kill -0 $pid 2>/dev/null; then echo early; else echo reaped; fi",
    );
    let input = json!({});
    let waiting = run_cli(&fifth, &fifth.profiles[0], &input, Some(&run));
    tokio::pin!(waiting);
    assert!(futures::poll!(waiting.as_mut()).is_pending());
    calls[0].abort();
    assert_eq!(waiting.await.unwrap(), output(0, "reaped\n", ""));
    for call in &calls {
        call.abort();
    }
    until("every slot back", || {
        run.slots.available_permits() == SLOTS_PER_EXECUTE
    })
    .await;
}

#[tokio::test]
async fn the_remaining_run_time_shortens_the_program_limit() {
    let host = Host::new();
    let program = host.tool("exec /bin/sleep 1000");
    assert_eq!(program.limits.timeout, Duration::from_secs(30));
    let started = Instant::now();
    let run = run_context(Duration::from_secs(2));
    let result = run_cli(&program, &program.profiles[0], &json!({}), Some(&run)).await;
    assert!(matches!(result, Err(CliError::TimedOut)), "{result:?}");
    assert!(started.elapsed() >= Duration::from_secs(2));
    assert!(started.elapsed() < PATIENCE);
}

#[tokio::test]
async fn an_expired_call_never_starts() {
    let host = Host::new();
    let program = host.tool("echo > started");
    let run = run_context(Duration::from_millis(200));
    let held = Arc::clone(&run.slots)
        .acquire_many_owned(SLOTS_PER_EXECUTE as u32)
        .await
        .unwrap();
    let queued = run_cli(&program, &program.profiles[0], &json!({}), Some(&run)).await;
    assert!(matches!(queued, Err(CliError::Expired)), "{queued:?}");
    drop(held);
    let admitted = run_cli(&program, &program.profiles[0], &json!({}), Some(&run)).await;
    assert!(matches!(admitted, Err(CliError::Expired)), "{admitted:?}");
    assert_eq!(run.slots.available_permits(), SLOTS_PER_EXECUTE);
    assert!(!host.root("started").exists());
}

#[tokio::test]
async fn secrets_are_redacted_whatever_the_exit() {
    set_token("tok-secret");
    let host = Host::new();
    let leak = "printf 'out tok-'\n/bin/sleep 0.05\necho secret\necho \"err $GH_TOKEN\" >&2";
    for code in [0, 3] {
        let program = host.program("gh", GH_ENV, &format!("{leak}\nexit {code}"));
        assert_eq!(
            call(&program).await.unwrap(),
            output(code, "out [redacted]\n", "err [redacted]\n")
        );
    }
    let program = host.program("gh", GH_ENV, &format!("{leak}\nkill -KILL $$"));
    match call(&program).await {
        Err(CliError::Signalled { signal: 9, stderr }) => assert_eq!(stderr, "err [redacted]\n"),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn structured_output_is_redacted_or_refused() {
    set_token("tok\"secret");
    let host = Host::new();
    let body = format!("{GH_ENV}\noutput = {{ json = {{}} }}");
    let program = host.program("gh", &body, r#"printf '{"a":"tok\\"secret"}'"#);
    assert_eq!(
        call(&program).await.unwrap(),
        output(0, r#"{"a":"[redacted]"}"#, "")
    );
    let program = host.program("gh", &body, r#"printf '{"a":"tok\\"secret"'"#);
    let error = call(&program).await.unwrap_err();
    assert!(matches!(error, CliError::Output(OutputError::Malformed)));
    assert!(!format!("{error} {error:?}").contains("secret"));
}

#[tokio::test]
async fn a_start_failure_is_redacted() {
    set_token("Permission denied");
    let host = Host::new();
    let path = host.write("bin", "gh", "#!/bin/sh\n");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    let program = host.load("gh", GH_ENV, &path).unwrap();
    let run = run_context(Duration::from_secs(600));
    let error = run_cli(&program, &program.profiles[0], &json!({}), Some(&run))
        .await
        .unwrap_err();
    assert!(matches!(error, CliError::Host { .. }), "{error:?}");
    let shown = format!("{error} {error:?}");
    assert!(shown.contains("[redacted]") && !shown.contains("Permission"));
    assert_eq!(run.slots.available_permits(), SLOTS_PER_EXECUTE);
}

#[test]
fn stopping_the_runtime_kills_the_group() {
    let host = Host::new();
    let gone = host.holders_gone("alive");
    let program = host.tool("exec 3>alive\n/bin/sleep 1000 &\necho > started\n/bin/sleep 1000");
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.spawn(async move { call(&program).await });
    runtime.block_on(until("program start", || host.root("started").exists()));
    runtime.shutdown_background();
    assert!(gone.recv_timeout(PATIENCE).is_ok());
}

fn events() -> Vec<Event> {
    std::mem::take(&mut EVENTS.lock().unwrap())
}

#[tokio::test]
async fn the_group_is_signalled_before_the_reap_and_never_after() {
    use Event::{Reaped, Signal};
    let host = Host::new();
    call(&host.tool("echo done")).await.unwrap();
    assert_eq!(events(), [Signal(libc::SIGKILL), Reaped]);
    let mut program = host.tool("exec /bin/sleep 1000");
    program.limits.timeout = Duration::from_millis(50);
    let result = call(&program).await;
    assert!(matches!(result, Err(CliError::TimedOut)), "{result:?}");
    assert_eq!(
        events(),
        [Signal(libc::SIGTERM), Signal(libc::SIGKILL), Reaped]
    );
}

#[tokio::test]
async fn a_program_may_finish_its_term_handler_before_the_kill() {
    let host = Host::new();
    let path = host.write(
        "bin",
        "tool",
        "#!/bin/sh\ntrap 'echo > termed; exit' TERM\necho > ready\nwhile :; do /bin/sleep 0.05; done\n",
    );
    let mut exits = signal(SignalKind::child()).unwrap();
    let leader = Command::new(path)
        .current_dir(host.root(""))
        .process_group(0)
        .spawn()
        .unwrap();
    let mut group = Group::new(leader).unwrap();
    until("program start", || host.root("ready").exists()).await;
    group.terminate(&mut exits, PATIENCE).await.unwrap();
    group.reap().await.unwrap();
    assert!(host.root("termed").exists());
}

fn waiting_group(host: &Host, script: &str) -> (Group, std::io::PipeWriter) {
    let path = host.write("bin", "tool", &format!("#!/bin/sh\n{script}\nread line\n"));
    let (reader, writer) = std::io::pipe().unwrap();
    let leader = Command::new(path)
        .current_dir(host.root(""))
        .stdin(reader)
        .process_group(0)
        .spawn()
        .unwrap();
    (Group::new(leader).unwrap(), writer)
}

#[tokio::test]
async fn a_refused_stop_is_forgiven_once_the_leader_exits_in_the_grace() {
    use Event::{Reaped, Signal};
    let host = Host::new();
    let gone = host.holders_gone("alive");
    let mut exits = signal(SignalKind::child()).unwrap();
    let (mut group, input) = waiting_group(&host, "exec 3>alive\n/bin/sleep 1000 &");
    *REFUSED.lock().unwrap() = vec![libc::SIGTERM];
    let (stopped, ()) = tokio::join!(biased; group.terminate(&mut exits, PATIENCE), async {
        drop(input)
    });
    assert!(group.leader_exited().unwrap());
    group.reap().await.unwrap();
    assert_eq!(
        events(),
        [Signal(libc::SIGTERM), Signal(libc::SIGKILL), Reaped]
    );
    until("helper death", || gone.try_recv().is_ok()).await;
    assert_eq!(stopped.is_ok(), cfg!(target_os = "macos"), "{stopped:?}");
}

#[tokio::test]
async fn a_refused_stop_is_reported_while_the_leader_runs() {
    let host = Host::new();
    let mut exits = signal(SignalKind::child()).unwrap();
    for refused in [vec![libc::SIGTERM], vec![libc::SIGTERM, libc::SIGKILL]] {
        let (mut group, _input) = waiting_group(&host, "");
        *REFUSED.lock().unwrap() = refused;
        let stopped = group.terminate(&mut exits, Duration::ZERO).await;
        assert!(
            matches!(stopped, Err(CliError::Host { action: "stop", .. })),
            "{stopped:?}"
        );
        REFUSED.lock().unwrap().clear();
        let _ = group.signal(libc::SIGKILL);
        group.reap().await.unwrap();
    }
}

const MISSED_MEMBER: &str = "trap '' TERM\nexec 3>alive\n/bin/cat < hold > /dev/null 2>&1 &";

struct MissedMember {
    host: Host,
    gone: mpsc::Receiver<()>,
    _hold: std::fs::File,
}

impl MissedMember {
    fn new(kills_to_swallow: usize) -> Self {
        let host = Host::new();
        let gone = host.holders_gone("alive");
        let hold = std::fs::File::options()
            .read(true)
            .write(true)
            .open(host.fifo("hold"))
            .unwrap();
        *KILLS_TO_SWALLOW.lock().unwrap() = kills_to_swallow;
        Self {
            host,
            gone,
            _hold: hold,
        }
    }

    async fn is_dead(&self) {
        until("missed member death", || self.gone.try_recv().is_ok()).await;
    }

    async fn finish(&self) -> Result<CliOutput, CliError> {
        call(&self.host.tool(&format!("{MISSED_MEMBER}\necho done"))).await
    }

    async fn cancel(&self) -> Result<Finished, CliError> {
        let path = self.host.write(
            "bin",
            "tool",
            &format!("#!/bin/sh\n{MISSED_MEMBER}\ntrap exit TERM\necho > ready\nwhile :; do /bin/sleep 0.05; done\n"),
        );
        let mut command = Command::new(path);
        command.current_dir(self.host.root("")).process_group(0);
        let (sender, cancelled) = oneshot::channel();
        let (stopped, ()) = tokio::join!(
            run_group(command, Instant::now() + 4 * PATIENCE, 1, cancelled),
            async {
                until("program start", || self.host.root("ready").exists()).await;
                drop(sender);
            }
        );
        stopped
    }

    async fn drop_group(&self) {
        let (group, input) = waiting_group(&self.host, MISSED_MEMBER);
        drop(input);
        until("leader exit", || group.leader_exited().unwrap()).await;
        drop(group);
    }
}

fn assert_killed_again_before_the_reap(events: &[Event]) {
    let (last, kills) = events.split_last().unwrap();
    assert_eq!(*last, Event::Reaped);
    assert!(kills.len() >= 2, "{events:?}");
    assert!(
        kills
            .iter()
            .all(|event| *event == Event::Signal(libc::SIGKILL)),
        "{events:?}"
    );
}

fn assert_not_stopped<T: std::fmt::Debug>(result: Result<T, CliError>) {
    let error = result.unwrap_err();
    assert_eq!(
        error.to_string(),
        "could not stop the program: a process in its group is still running"
    );
}

#[tokio::test]
async fn a_member_missed_by_the_kill_is_killed_again_after_a_normal_exit() {
    let missed = MissedMember::new(1);
    assert_eq!(missed.finish().await.unwrap(), output(0, "done\n", ""));
    missed.is_dead().await;
    assert_killed_again_before_the_reap(&events());
}

#[tokio::test]
async fn a_member_missed_by_the_kill_is_killed_again_after_a_stop() {
    let missed = MissedMember::new(1);
    let result = missed.cancel().await;
    assert!(matches!(result.err(), Some(CliError::Cancelled)));
    missed.is_dead().await;
    let events = events();
    assert_eq!(events[0], Event::Signal(libc::SIGTERM));
    assert_killed_again_before_the_reap(&events[1..]);
}

#[tokio::test]
async fn a_member_missed_by_the_kill_is_killed_again_on_drop() {
    let missed = MissedMember::new(1);
    missed.drop_group().await;
    missed.is_dead().await;
    assert!(!events().contains(&Event::Reaped));
}

#[tokio::test]
async fn a_normal_exit_reports_a_member_that_outlives_every_kill() {
    let missed = MissedMember::new(usize::MAX);
    assert_not_stopped(missed.finish().await);
    assert!(missed.gone.try_recv().is_err());
    assert_killed_again_before_the_reap(&events());
}

#[tokio::test]
async fn a_stop_reports_a_member_that_outlives_every_kill() {
    let missed = MissedMember::new(usize::MAX);
    assert_not_stopped(missed.cancel().await.map(|_| ()));
    assert!(missed.gone.try_recv().is_err());
    assert_killed_again_before_the_reap(&events()[1..]);
}

#[tokio::test]
async fn a_drop_gives_up_on_a_member_that_outlives_every_kill() {
    let missed = MissedMember::new(usize::MAX);
    missed.drop_group().await;
    assert!(missed.gone.try_recv().is_err());
    assert!(events().len() >= 2);
}

#[tokio::test]
async fn only_a_running_member_keeps_a_group_alive() {
    let host = Host::new();
    let (mut group, input) = waiting_group(&host, "");
    assert!(has_running_member(group.id).unwrap());
    drop(input);
    until("leader exit", || group.leader_exited().unwrap()).await;
    assert!(!has_running_member(group.id).unwrap());
    let mut member = Command::new("/bin/sleep")
        .arg("1000")
        .process_group(group.id)
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    assert!(has_running_member(group.id).unwrap());
    member.kill().await.unwrap();
    assert!(!has_running_member(group.id).unwrap());
    group.reap().await.unwrap();
}

#[test]
fn a_proc_stat_line_tells_a_running_member_from_a_zombie() {
    for (stat, running) in [
        ("12 (sleep) S 1 7 7 0", true),
        ("12 (a) Z 9 (b) R 1 7 7 0", true),
        ("12 (sleep) Z 1 7 7 0", false),
        ("12 (sleep) X 1 7 7 0", false),
        ("12 (sleep) S 7 8 7 0", false),
        ("12", false),
    ] {
        assert_eq!(stat_is_running_member(stat, 7), running, "{stat}");
    }
}

#[test]
fn the_shared_tool_timeout_shortens_the_program_limit() {
    crate::TOOL_TIMEOUT_SECS.set(1).unwrap();
    let now = Instant::now();
    let second = Duration::from_secs(1);
    assert_eq!(call_deadline(30 * second, None, now), now + second);
    assert_eq!(call_deadline(second / 2, None, now), now + second / 2);
    let run = CliRunContext::new(now + second / 4, 1);
    assert_eq!(call_deadline(second / 2, Some(&run), now), now + second / 4);
}

#[test]
fn the_final_drain_ends_with_the_call() {
    let now = Instant::now();
    let soon = now + DRAIN_LIMIT / 2;
    assert_eq!(drain_deadline(soon, now), soon);
    assert_eq!(
        drain_deadline(now + 2 * DRAIN_LIMIT, now),
        now + DRAIN_LIMIT
    );
}

#[tokio::test]
async fn a_supervisor_gets_a_bounded_allowance_to_clean_up() {
    let slow = tokio::spawn(tokio::time::sleep(Duration::from_millis(50)));
    settled(slow, Instant::now()).await.unwrap();
    let stuck = tokio::spawn(std::future::pending::<()>());
    let result = timeout(PATIENCE, settled(stuck, Instant::now() - SETTLE_LIMIT))
        .await
        .unwrap();
    assert!(matches!(result, Err(CliError::StillStopping)), "{result:?}");
}

#[tokio::test]
async fn a_call_that_is_over_before_the_spawn_starts_nothing() {
    let missing = || Command::new("/nonexistent/program");
    let (sender, dropped) = oneshot::channel();
    drop(sender);
    let result = run_group(missing(), Instant::now() + PATIENCE, 1, dropped).await;
    assert!(matches!(result.err(), Some(CliError::Cancelled)));
    let (_sender, live) = oneshot::channel();
    let result = run_group(missing(), Instant::now(), 1, live).await;
    assert!(matches!(result.err(), Some(CliError::Expired)));
}

#[tokio::test]
async fn an_expired_call_never_reads_input_or_credentials() {
    std::env::remove_var("MCPTOOLS_TEST_GH_TOKEN");
    let host = Host::new();
    let program = host.program("gh", GH_ENV, "echo > started");
    let run = run_context(Duration::ZERO);
    for input in [json!({}), json!({ "x": 1 })] {
        let result = run_cli(&program, &program.profiles[0], &input, Some(&run)).await;
        assert!(matches!(result, Err(CliError::Expired)), "{result:?}");
    }
    assert_eq!(run.slots.available_permits(), SLOTS_PER_EXECUTE);
}

#[test]
fn a_refused_signal_only_means_gone_once_the_leader_exited() {
    let errno = io::Error::from_raw_os_error;
    assert!(group_is_gone(&errno(libc::ESRCH), false));
    assert!(!group_is_gone(&errno(libc::EPERM), false));
    assert_eq!(
        group_is_gone(&errno(libc::EPERM), true),
        cfg!(target_os = "macos")
    );
    assert!(!group_is_gone(&errno(libc::EINVAL), true));
}

#[tokio::test]
async fn a_failed_exit_with_unreadable_output_keeps_its_code_and_stderr() {
    set_token("tok-secret");
    let host = Host::new();
    let body = format!("{GH_ENV}\noutput = {{ json = {{}} }}");
    for (stdout, reason) in [
        ("oops tok-secret", OutputError::Malformed),
        ("\\377", OutputError::NotUtf8(OutputStream::Stdout)),
    ] {
        let script = format!("printf '{stdout}'\necho \"err $GH_TOKEN\" >&2\nexit 4");
        let error = call(&host.program("gh", &body, &script)).await.unwrap_err();
        assert!(!format!("{error} {error:?}").contains("oops"));
        match error {
            CliError::UnreadableExit {
                exit_code: 4,
                stderr: Some(stderr),
                error,
            } => assert_eq!((stderr.as_str(), error), ("err [redacted]\n", reason)),
            other => panic!("{other:?}"),
        }
    }
    let program = host.program("gh", &body, "printf '\\377' >&2\nexit 4");
    let error = call(&program).await.unwrap_err();
    assert!(
        matches!(
            error,
            CliError::UnreadableExit {
                exit_code: 4,
                stderr: None,
                error: OutputError::NotUtf8(OutputStream::Stderr)
            }
        ),
        "{error:?}"
    );
    set_token("t");
    let mut program = host.program("gh", &body, "printf oops\nprintf tttt >&2\nexit 4");
    program.limits.output_bytes = 39;
    let error = call(&program).await.unwrap_err();
    assert!(matches!(error, CliError::OutputLimit(39)), "{error:?}");
}

#[tokio::test]
async fn a_pipe_never_reads_or_keeps_more_than_one_excess_byte() {
    let source = [b'x'; 100];
    let mut pipe = Pipe::new(Some(&source[..]));
    assert_eq!(pipe.fill(3).await.unwrap(), 4);
    assert_eq!(pipe.source.unwrap().len(), 96);
    assert!(pipe.bytes.len() <= 3);
    let mut pipe = Pipe::new(Some(&source[..]));
    assert_eq!(pipe.fill(100).await.unwrap(), 100);
    assert_eq!(pipe.fill(0).await.unwrap(), 0);
    assert_eq!(pipe.bytes, source);
}

const PRINT_HOME: &str = "/usr/bin/env | /usr/bin/grep '^HOME=' || echo none";
const REX_READ: &str = r#"exposure = "read_only""#;
const REX_BLOCK_WRITE: &str = r#"exposure = "write"
allow_restricted = true
no_subcommands = true
flags = [{ name = "-b, --block", required = true, value = { name = "B", kind = "literal" } }]"#;

fn inheriting(host: &Host, binary: &str, names: &str, script: &str) -> LoadedCli {
    let path = host.write("bin", binary, &format!("#!/bin/sh\n{script}\n"));
    let commands =
        format!("inherit_env = {names}\n[commands.{binary}]\nexposure = \"read_only\"\n");
    host.load_commands(binary, &commands, &path).unwrap()
}

#[tokio::test]
async fn only_listed_variables_reach_the_program() {
    std::env::set_var("HOME", "/marker/home");
    let host = Host::new();
    let listed = inheriting(&host, "tool", r#"["HOME"]"#, PRINT_HOME);
    assert_eq!(call(&listed).await.unwrap().stdout, "HOME=/marker/home\n");
    assert_eq!(read_version(&listed).await.unwrap(), "HOME=/marker/home\n");
    for binary in ["tool", "gh"] {
        let other = host.program(binary, "", PRINT_HOME);
        assert_eq!(call(&other).await.unwrap().stdout, "none\n", "{binary}");
        assert_eq!(read_version(&other).await.unwrap(), "none\n", "{binary}");
    }
    let rex = host.rex("rex ls", REX_READ, PRINT_HOME);
    assert_eq!(call(&rex).await.unwrap().stdout, "none\n");
}

#[tokio::test]
async fn an_inherited_variable_never_replaces_a_set_one() {
    std::env::set_var("LC_ALL", "marker");
    let host = Host::new();
    let tool = inheriting(&host, "tool", r#"["LC_ALL"]"#, "echo \"$LC_ALL\"");
    assert_eq!(call(&tool).await.unwrap().stdout, "C\n");
}

#[tokio::test]
async fn a_program_never_starts_without_its_inherited_variables() {
    let host = Host::new();
    std::env::set_var("HOME", "/marker/home");
    let names = r#"["HOME", "MCPTOOLS_TEST_PLACE"]"#;
    let listed = inheriting(&host, "listed", names, "echo > started");
    let tool = host.tool("echo ran");
    for place in [None, Some("")] {
        match place {
            Some(place) => std::env::set_var("MCPTOOLS_TEST_PLACE", place),
            None => std::env::remove_var("MCPTOOLS_TEST_PLACE"),
        }
        for error in [
            call(&listed).await.unwrap_err(),
            read_version(&listed).await.unwrap_err(),
        ] {
            assert!(
                error.to_string().contains("`MCPTOOLS_TEST_PLACE`"),
                "{error}"
            );
        }
        assert_eq!(call(&tool).await.unwrap().stdout, "ran\n");
    }
    assert!(!host.root("started").exists());
}

#[tokio::test]
async fn the_version_is_asked_with_the_listed_arguments() {
    let host = Host::new();
    let path = host.write("bin", "tool", "#!/bin/sh\necho \"$*\"\n");
    for (line, expected) in [
        ("", "--version\n"),
        ("version_args = [\"version\"]\n", "version\n"),
        ("version_args = [\"-v\", \"--short\"]\n", "-v --short\n"),
    ] {
        let root = host.root("");
        let file = CliFile::from_toml(&format!(
            "binary = \"tool\"\nversion = \"1\"\n{line}[sandbox]\nallowed_roots = [{root:?}]\ncwd = {root:?}\n[commands.tool]\nexposure = \"read_only\"\n"
        ))
        .unwrap();
        let tool = LoadedCli::new(&file, &path).unwrap();
        assert_eq!(read_version(&tool).await.unwrap(), expected);
    }
}

#[tokio::test]
async fn unsafe_input_to_a_lifted_command_never_starts_rex() {
    let host = Host::new();
    for command in ["rex capture", "rex send", "rex send-key", "rex split"] {
        let rex = host.rex(command, REX_BLOCK_WRITE, "echo > started");
        let result = call(&rex).await;
        assert!(matches!(result, Err(CliError::Input(_))), "{result:?}");
    }
    let api = r#"exposure = "write"
allow_restricted = true
no_subcommands = true
double_dash = true
args = [{ one = { name = "ARGS", kind = "json_object" } }]"#;
    let rex = host.rex("rex api call session.new_layer", api, "echo > started");
    for text in ["@/etc/hosts", "-", "[]", "{"] {
        let result = run_cli(&rex, &rex.profiles[0], &json!({ "ARGS": text }), None).await;
        assert!(matches!(result, Err(CliError::Input(_))), "{result:?}");
    }
    assert!(!host.root("started").exists());
}

#[tokio::test]
async fn send_without_text_reads_an_empty_input() {
    let host = Host::new();
    let body = format!(
        "{REX_BLOCK_WRITE}\nargs = [{{ one = {{ name = \"TEXT\", kind = \"literal\", arity = \"optional\" }} }}]"
    );
    let rex = host.rex("rex send", &body, "/bin/cat\necho \"$*\"");
    let found = run_cli(&rex, &rex.profiles[0], &json!({ "block": "logs" }), None).await;
    assert_eq!(
        found.unwrap(),
        output(0, "send --autostart=false --block logs\n", "")
    );
}
