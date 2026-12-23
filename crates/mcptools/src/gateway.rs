#[cfg(unix)]
mod cli;
#[cfg(not(unix))]
#[path = "gateway/cli_unsupported.rs"]
mod cli;
#[cfg(unix)]
mod cli_runner;
mod cli_shared;
mod http;
mod login;
mod oauth;
mod status;

#[cfg(test)]
mod github_tests;
#[cfg(test)]
mod login_tests;
#[cfg(test)]
mod timeout_tests;

pub use cli_shared::{CliOutput, CliRunContext};
pub use oauth::{run, App};

use crate::prelude::*;
use mcptools_core::cli::CliCatalog;
use mcptools_core::gateway::{
    self, Cache, GatewayTool, StartupFailure, ToolSource, Upstream, UpstreamTool,
};
use serde_json::{json, Value};
use std::path::Path;
use std::process::Stdio;
use std::sync::{OnceLock, PoisonError, RwLock};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::Mutex;

static GATEWAY: OnceLock<Gateway> = OnceLock::new();
#[cfg(test)]
static GITHUB_STATUS_BASE: OnceLock<String> = OnceLock::new();
#[cfg(test)]
static GITHUB_UPSTREAM_ORIGIN: OnceLock<String> = OnceLock::new();
const MESSAGE_LIMIT: u64 = 4 * 1024 * 1024;
fn timeout_unit_ms() -> Option<u64> {
    std::env::var("MCPTOOLS_GATEWAY_TIMEOUT_UNIT_MS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
}

fn startup_timeout_secs() -> u64 {
    crate::tool_timeout(gateway::DEFAULT_STARTUP_TIMEOUT_SECS).as_secs()
}

fn startup_timeout() -> Duration {
    gateway::timeout_duration(startup_timeout_secs(), timeout_unit_ms())
}

fn call_timeout_secs() -> u64 {
    crate::tool_timeout(gateway::DEFAULT_TIMEOUT_SECS).as_secs()
}

#[cfg(test)]
fn call_timeout() -> Duration {
    gateway::timeout_duration(call_timeout_secs(), timeout_unit_ms())
}

fn upstream_timeout(config: &gateway::Config, upstream: &Upstream, default_secs: u64) -> Duration {
    gateway::timeout_duration(
        config.request_timeout_secs(upstream, default_secs),
        timeout_unit_ms(),
    )
}

struct Gateway {
    tools: RwLock<Vec<GatewayTool>>,
    discovered: std::sync::Mutex<Vec<Vec<UpstreamTool>>>,
    config: gateway::Config,
    clients: Vec<Mutex<Option<Client>>>,
    programs: cli::Programs,
}

impl Gateway {
    fn tools(&self) -> Vec<GatewayTool> {
        let mut tools = self
            .tools
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        tools.extend(self.programs.catalog.tools.iter().cloned());
        tools
    }
}

struct StdioClient {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    reaper: Child,
    reaper_output: ChildStdout,
    lease: Option<ChildStdin>,
    next_id: u64,
}

pub fn tools() -> Vec<GatewayTool> {
    GATEWAY.get().map_or_else(Vec::new, Gateway::tools)
}

pub fn upstream_name(source: ToolSource) -> Option<String> {
    let gateway = GATEWAY.get()?;
    match source {
        ToolSource::Mcp(index) => Some(gateway.config.upstreams.get(index)?.prefix.clone()),
        ToolSource::Cli(index) => gateway.programs.label(index),
    }
}

pub fn cli_catalog() -> Option<&'static CliCatalog> {
    GATEWAY.get().map(|gateway| &gateway.programs.catalog)
}

pub async fn call_cli(
    tool: &GatewayTool,
    arguments: Option<Value>,
    run: Option<&CliRunContext>,
) -> Result<Value, crate::mcp::JsonRpcError> {
    let gateway = GATEWAY.get().ok_or_else(|| crate::mcp::JsonRpcError {
        code: -32603,
        message: "Gateway not initialized".into(),
        data: None,
    })?;
    let arguments = arguments.unwrap_or_else(|| json!({}));
    gateway.programs.call(tool, &arguments, run).await
}

pub fn check_cli_versions() {
    if let Some(gateway) = GATEWAY.get() {
        tokio::spawn(gateway.programs.check_versions());
    }
}

pub async fn status_rows(offline: bool) -> Vec<mcptools_core::gateway_status::Row> {
    let Some(gateway) = GATEWAY.get() else {
        return Vec::new();
    };
    login::overlay(status::collect(&gateway.config, !offline).await)
}

pub async fn login(name: &str) -> Result<mcptools_core::gateway_login::LoginOutput> {
    login::start(name).await
}

pub async fn auth_notices() -> Vec<String> {
    let Some(gateway) = GATEWAY.get() else {
        return Vec::new();
    };
    let with_tools: Vec<String> = gateway
        .tools()
        .iter()
        .filter_map(|tool| upstream_name(tool.source))
        .collect();
    let rows = status::collect(&gateway.config, false).await;
    mcptools_core::gateway_status::auth_notices(&rows, &with_tools)
}

async fn reconnect(name: &str) -> Result<()> {
    let gateway = GATEWAY
        .get()
        .ok_or_else(|| eyre!("Gateway not initialized"))?;
    let index = gateway
        .config
        .upstreams
        .iter()
        .position(|upstream| upstream.prefix == name)
        .ok_or_else(|| eyre!("Unknown upstream"))?;
    let upstream = &gateway.config.upstreams[index];
    let mut slot = gateway.clients[index].lock().await;
    if let Some(stale) = slot.take() {
        stale.stop().await;
    }
    let mut client = tokio::time::timeout(startup_timeout(), Client::start(upstream))
        .await
        .map_err(|_| eyre!("Upstream connection timed out"))??;
    let tools = match tokio::time::timeout(startup_timeout(), client.discover()).await {
        Ok(Ok(tools)) => tools,
        _ => {
            client.stop().await;
            return Err(eyre!("Upstream catalog fetch failed"));
        }
    };
    let merged = {
        let mut discovered = gateway
            .discovered
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let previous = std::mem::replace(&mut discovered[index], tools);
        let merged = gateway::merge_tools(
            &gateway.config,
            &discovered,
            crate::mcp::tools::reserved_names().chain(gateway.programs.catalog.names()),
        );
        if merged.is_err() {
            discovered[index] = previous;
        }
        merged
    };
    let merged = match merged {
        Ok(merged) => merged,
        Err(error) => {
            client.stop().await;
            return Err(error.into());
        }
    };
    *gateway
        .tools
        .write()
        .unwrap_or_else(PoisonError::into_inner) = merged;
    *slot = Some(client);
    Ok(())
}

pub async fn initialize() -> Result<()> {
    let path = crate::config::path()?;
    initialize_from(&path).await
}

async fn initialize_from(path: &Path) -> Result<()> {
    let config = crate::config::load(path)?.unwrap_or_default().gateway;
    #[cfg(not(unix))]
    if config
        .upstreams
        .iter()
        .any(|upstream| upstream.url.is_none())
    {
        return Err(eyre!("Local upstreams require Unix process supervision"));
    }
    let cache_path = mcptools_core::config::cache_path(path)?;
    let mut outcomes = Vec::new();
    let mut clients = Vec::new();
    for upstream in &config.upstreams {
        let started = tokio::time::timeout(startup_timeout(), Client::start(upstream)).await;
        let mut client = match started {
            Ok(Ok(client)) => client,
            Ok(Err(error)) if error.downcast_ref::<gateway::Error>().is_some() => {
                outcomes.push(Err(StartupFailure::Headers(error.to_string())));
                clients.push(Mutex::new(None));
                continue;
            }
            _ => {
                outcomes.push(Err(StartupFailure::Connect));
                clients.push(Mutex::new(None));
                continue;
            }
        };
        match tokio::time::timeout(startup_timeout(), client.discover()).await {
            Ok(Ok(tools)) => {
                outcomes.push(Ok(tools));
                clients.push(Mutex::new(Some(client)));
            }
            _ => {
                client.stop().await;
                outcomes.push(Err(StartupFailure::Discover));
                clients.push(Mutex::new(None));
            }
        }
    }
    let discovered: Vec<Vec<UpstreamTool>> = outcomes
        .iter()
        .map(|outcome| outcome.as_ref().map_or_else(|_| Vec::new(), Clone::clone))
        .collect();
    let result = (|| -> Result<Vec<GatewayTool>> {
        let catalog =
            gateway::startup_catalog(&config, outcomes, crate::mcp::tools::reserved_names())?;
        for warning in catalog.warnings {
            std::eprintln!("{warning}");
        }
        let cacheable = catalog.cacheable.filter(|tools| !tools.is_empty());
        if let Some(discovered) = cacheable {
            let cache = Cache {
                version: 1,
                fingerprint: gateway::fingerprint(&config),
                tools: discovered,
            };
            let mut staged = tempfile::NamedTempFile::new_in(
                path.parent()
                    .filter(|path| !path.as_os_str().is_empty())
                    .unwrap_or(Path::new(".")),
            )?;
            serde_json::to_writer(&mut staged, &cache)?;
            staged.as_file_mut().sync_all()?;
            staged.persist(&cache_path).map_err(|error| eyre!(error))?;
        }
        Ok(catalog.tools)
    })();
    let tools = match result {
        Ok(tools) => tools,
        Err(error) => {
            stop_clients(clients).await;
            return Err(error);
        }
    };
    let taken = crate::mcp::tools::reserved_names()
        .chain(["console", "fetch", "present"].map(String::from))
        .chain(tools.iter().map(|tool| tool.name.clone()))
        .collect();
    let programs = cli::Programs::load(&path.with_file_name("cli"), &taken);
    if config.upstreams.is_empty() && programs.catalog.is_empty() {
        return Ok(());
    }
    GATEWAY
        .set(Gateway {
            tools: RwLock::new(tools),
            discovered: std::sync::Mutex::new(discovered),
            config,
            clients,
            programs,
        })
        .map_err(|_| eyre!("Gateway already initialized"))?;
    Ok(())
}

async fn stop_clients(clients: Vec<Mutex<Option<Client>>>) {
    for client in clients {
        if let Some(client) = client.into_inner() {
            client.stop().await;
        }
    }
}

pub async fn shutdown() {
    if let Some(gateway) = GATEWAY.get() {
        for client in &gateway.clients {
            if let Some(client) = client.lock().await.take() {
                client.stop().await;
            }
        }
    }
}

pub async fn call(name: &str, arguments: Option<Value>) -> Result<Value> {
    let gateway = GATEWAY
        .get()
        .ok_or_else(|| eyre!("Gateway not initialized"))?;
    let tool = gateway
        .tools()
        .into_iter()
        .find(|tool| tool.name == name)
        .ok_or_else(|| eyre!("Unknown upstream tool"))?;
    let arguments = arguments.unwrap_or_else(|| json!({}));
    if !arguments.is_object() {
        return Err(eyre!("Upstream arguments must be an object"));
    }
    let ToolSource::Mcp(index) = tool.source else {
        return Err(eyre!("Unknown upstream tool"));
    };
    let mut slot = gateway.clients[index].lock().await;
    let upstream = &gateway.config.upstreams[index];
    if slot.is_none() {
        *slot = Some(Client::start(upstream).await?);
    }
    let mut client = slot
        .take()
        .ok_or_else(|| eyre!("Missing upstream client"))?;
    let result = client
        .request(
            "tools/call",
            json!({"name": tool.original_name, "arguments": arguments}),
            upstream_timeout(&gateway.config, upstream, call_timeout_secs()),
        )
        .await;
    if result.is_ok() {
        *slot = Some(client);
    } else {
        client.stop().await;
    }
    result
}

enum Client {
    Stdio(Box<StdioClient>),
    Http(Box<http::Client>),
}

impl Client {
    async fn start(upstream: &Upstream) -> Result<Self> {
        if upstream.url.is_some() {
            Ok(Self::Http(Box::new(http::Client::start(upstream).await?)))
        } else {
            Ok(Self::Stdio(Box::new(StdioClient::start(upstream).await?)))
        }
    }

    async fn request(&mut self, method: &str, params: Value, timeout: Duration) -> Result<Value> {
        match self {
            Self::Stdio(client) => client.request(method, params, timeout).await,
            Self::Http(client) => client.request(method, params, timeout).await,
        }
    }

    async fn discover(&mut self) -> Result<Vec<UpstreamTool>> {
        let mut tools = Vec::new();
        let mut cursor = None;
        let mut cursors = std::collections::BTreeSet::new();
        for _ in 0..100 {
            let params = cursor
                .as_ref()
                .map_or_else(|| json!({}), |cursor| json!({"cursor": cursor}));
            let result = self
                .request("tools/list", params, startup_timeout())
                .await?;
            let page: Vec<UpstreamTool> = serde_json::from_value(result["tools"].clone())
                .map_err(|_| eyre!("Invalid upstream tools/list"))?;
            tools.extend(page);
            match result.get("nextCursor").filter(|value| !value.is_null()) {
                None => return Ok(tools),
                Some(Value::String(next)) if !next.is_empty() && cursors.insert(next.clone()) => {
                    cursor = Some(next.clone())
                }
                _ => return Err(eyre!("Invalid or repeated upstream cursor")),
            }
        }
        Err(eyre!("Upstream discovery exceeded 100 pages"))
    }

    async fn stop(self) {
        match self {
            Self::Stdio(client) => (*client).stop().await,
            Self::Http(client) => (*client).stop().await,
        }
    }
}

impl StdioClient {
    async fn start(upstream: &Upstream) -> Result<Self> {
        let mut command = Command::new(
            upstream
                .command
                .as_deref()
                .ok_or_else(|| eyre!("Missing upstream command"))?,
        );
        command
            .args(&upstream.args)
            .envs(&upstream.env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(false);
        let mut child = command
            .spawn()
            .map_err(|_| eyre!("Cannot start upstream {}", upstream.prefix))?;
        let pid = child.id().ok_or_else(|| eyre!("Missing upstream PID"))?;
        let reaper = (|| -> Result<Child> {
            let identity = crate::chrome_reaper::inspect(pid)?
                .ok_or_else(|| eyre!("Upstream exited during launch"))?;
            Ok(Command::new(std::env::current_exe()?)
                .arg("upstream-reaper")
                .arg("--identity")
                .arg(serde_json::to_string(&identity)?)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()?)
        })();
        let mut reaper = match reaper {
            Ok(reaper) => reaper,
            Err(error) => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                return Err(error);
            }
        };
        let lease = reaper.stdin.take();
        let reaper_output = reaper
            .stdout
            .take()
            .ok_or_else(|| eyre!("Missing reaper stdout"))?;
        let input = child
            .stdin
            .take()
            .ok_or_else(|| eyre!("Missing upstream stdin"))?;
        let output = BufReader::new(
            child
                .stdout
                .take()
                .ok_or_else(|| eyre!("Missing upstream stdout"))?,
        );
        let mut client = Self {
            child,
            input,
            output,
            reaper,
            reaper_output,
            lease,
            next_id: 0,
        };
        let initialized = client
            .request(
                "initialize",
                gateway::initialize_params(env!("MCPTOOLS_VERSION")),
                startup_timeout(),
            )
            .await?;
        if gateway::negotiate_initialize(&initialized).is_err() {
            return Err(eyre!(
                "Upstream does not support a compatible tools protocol"
            ));
        }
        client
            .send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
            .await?;
        Ok(client)
    }

    async fn send(&mut self, message: Value) -> Result<()> {
        let mut bytes = serde_json::to_vec(&message)?;
        if bytes.len() as u64 > MESSAGE_LIMIT {
            return Err(eyre!("Upstream message exceeds 4 MiB"));
        }
        bytes.push(b'\n');
        self.input.write_all(&bytes).await?;
        self.input.flush().await?;
        Ok(())
    }

    async fn request(&mut self, method: &str, params: Value, timeout: Duration) -> Result<Value> {
        tokio::time::timeout(timeout, async {
            let result = self.exchange(method, params).await?;
            self.lease
                .as_mut()
                .ok_or_else(|| eyre!("Missing reaper lease"))?
                .write_all(&[1])
                .await?;
            let mut acknowledgement = [0];
            self.reaper_output.read_exact(&mut acknowledgement).await?;
            Ok(result)
        })
        .await
        .map_err(|_| eyre!("Upstream request timed out; outcome may be uncertain; not retried"))?
    }

    async fn exchange(&mut self, method: &str, params: Value) -> Result<Value> {
        self.next_id += 1;
        let id = self.next_id;
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
            .await?;
        loop {
            let mut bytes = Vec::new();
            let count = (&mut self.output)
                .take(MESSAGE_LIMIT + 1)
                .read_until(b'\n', &mut bytes)
                .await?;
            if count == 0 || count as u64 > MESSAGE_LIMIT || bytes.last() != Some(&b'\n') {
                return Err(eyre!(
                    "Upstream closed or exceeded the 4 MiB message limit; outcome may be uncertain"
                ));
            }
            let response: Value =
                serde_json::from_slice(&bytes).map_err(|_| eyre!("Invalid upstream JSON"))?;
            if response["jsonrpc"] != "2.0" {
                return Err(eyre!("Invalid upstream JSON-RPC version"));
            }
            if response.get("method").is_some() {
                if let Some(id) = response.get("id") {
                    let result = if response["method"] == "ping" {
                        json!({"result": {}})
                    } else {
                        json!({"error": {"code": -32601, "message": "Client capability not supported"}})
                    };
                    let mut reply = result;
                    reply["jsonrpc"] = json!("2.0");
                    reply["id"] = id.clone();
                    self.send(reply).await?;
                }
                continue;
            }
            if response["id"] != id {
                return Err(eyre!("Unexpected upstream response ID"));
            }
            if response.get("error").is_some() {
                return Err(eyre!("Upstream JSON-RPC error; not retried"));
            }
            return response
                .get("result")
                .cloned()
                .ok_or_else(|| eyre!("Missing upstream result"));
        }
    }

    async fn stop(mut self) {
        self.lease.take();
        let _ = tokio::time::timeout(Duration::from_secs(3), self.reaper.wait()).await;
        let _ = self.child.kill().await;
        let _ = self.child.wait().await;
    }
}

impl Drop for StdioClient {
    fn drop(&mut self) {
        self.lease.take();
    }
}

#[derive(Debug, clap::Args)]
pub struct ReaperArgs {
    #[arg(long)]
    identity: String,
}

fn record_tree(
    identity: &mcptools_core::chrome::ProcessIdentity,
    processes: &mut Vec<mcptools_core::chrome::ProcessIdentity>,
) -> Result<()> {
    processes.extend(crate::chrome_reaper::process_tree(identity)?);
    let mut live = Vec::new();
    for process in processes.drain(..) {
        if crate::chrome_reaper::inspect(process.pid)?.as_ref() == Some(&process)
            && !live.contains(&process)
        {
            live.push(process);
        }
    }
    *processes = live;
    Ok(())
}

pub fn reap(args: ReaperArgs) -> Result<()> {
    use std::io::{Read, Write};
    let mut identity: mcptools_core::chrome::ProcessIdentity =
        serde_json::from_str(&args.identity)?;
    let mut processes = vec![identity.clone()];
    let mut bytes = [0; 1];
    while std::io::stdin().read(&mut bytes)? != 0 {
        if let Some(current) = crate::chrome_reaper::inspect(identity.pid)?
            .filter(|current| current.started == identity.started)
        {
            identity = current;
            record_tree(&identity, &mut processes)?;
        }
        if std::io::stdout()
            .write_all(&[1])
            .and_then(|()| std::io::stdout().flush())
            .is_err()
        {
            break;
        }
    }
    #[cfg(unix)]
    {
        if crate::chrome_reaper::inspect(identity.pid)?.as_ref() == Some(&identity) {
            record_tree(&identity, &mut processes)?;
        }
        crate::chrome_reaper::signal(&identity, "-TERM")?;
        wait_until_exited(std::slice::from_ref(&identity), Duration::from_millis(500));
        for process in processes.iter().rev() {
            crate::chrome_reaper::signal(process, "-TERM")?;
        }
        wait_until_exited(&processes, Duration::from_millis(100));
        for process in processes.iter().rev() {
            crate::chrome_reaper::signal(process, "-KILL")?;
        }
    }
    Ok(())
}

#[cfg(unix)]
fn wait_until_exited(processes: &[mcptools_core::chrome::ProcessIdentity], grace: Duration) {
    let deadline = std::time::Instant::now() + grace;
    loop {
        let any_alive = processes.iter().any(|process| {
            crate::chrome_reaper::inspect(process.pid)
                .ok()
                .flatten()
                .as_ref()
                == Some(process)
        });
        if !any_alive {
            return;
        }
        let Some(remaining) = deadline.checked_duration_since(std::time::Instant::now()) else {
            return;
        };
        std::thread::sleep(remaining.min(Duration::from_millis(15)));
    }
}

fn github_tool(name: &str) -> Result<(&'static Gateway, usize, GatewayTool)> {
    let gateway = GATEWAY.get().ok_or_else(|| {
        eyre!(mcptools_core::github::missing_upstream_tool(
            "pull_request_read"
        ))
    })?;
    let tools = gateway.tools();
    let mut roots = tools.iter().filter_map(|tool| match tool.source {
        ToolSource::Mcp(index)
            if tool.original_name == "pull_request_read" && !tool.requires_writes =>
        {
            Some(index)
        }
        _ => None,
    });
    let root = roots.next().ok_or_else(|| {
        eyre!(mcptools_core::github::missing_upstream_tool(
            "pull_request_read"
        ))
    })?;
    if roots.next().is_some() {
        return Err(eyre!("Multiple read-only GitHub upstreams"));
    }
    #[cfg(test)]
    let origin = GITHUB_UPSTREAM_ORIGIN.get().map_or(
        mcptools_core::github::GITHUB_UPSTREAM_ORIGIN,
        String::as_str,
    );
    #[cfg(not(test))]
    let origin = mcptools_core::github::GITHUB_UPSTREAM_ORIGIN;
    let upstream = &gateway.config.upstreams[root];
    if !mcptools_core::github::is_github_upstream(upstream.url.as_deref(), origin) {
        return Err(eyre!(
            "GitHub upstream {} must use url {origin}",
            upstream.prefix
        ));
    }
    let tool = tools
        .iter()
        .find(|tool| {
            tool.source == ToolSource::Mcp(root)
                && tool.original_name == name
                && !tool.requires_writes
        })
        .ok_or_else(|| eyre!(mcptools_core::github::missing_upstream_tool(name)))?;
    Ok((gateway, root, tool.clone()))
}

pub async fn github_call(name: &str, arguments: Value) -> Result<Value> {
    let (_, _, tool) = github_tool(name)?;
    call(&tool.name, Some(arguments)).await
}

pub async fn github_status(owner: &str, repo: &str, sha: &str) -> Result<Value> {
    let (gateway, index, _) = github_tool("pull_request_read")?;
    let upstream = &gateway.config.upstreams[index];
    let mut environment = std::collections::BTreeMap::new();
    for value in upstream.headers.values() {
        let template = gateway::EnvTemplate::parse(value).map_err(|reason| eyre!(reason))?;
        for name in template.variables() {
            if let Ok(value) = std::env::var(name) {
                environment.insert(name.to_owned(), value);
            }
        }
    }
    let headers = gateway::resolve_http_headers(upstream, &environment)?;
    let authorization = headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("authorization"))
        .map(|(_, value)| value)
        .filter(|value| value.starts_with("Bearer ") && value.len() > 7)
        .ok_or_else(|| eyre!("GitHub upstream requires an Authorization: Bearer header"))?;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(upstream_timeout(
            &gateway.config,
            upstream,
            startup_timeout_secs(),
        ))
        .build()?;
    #[cfg(test)]
    let base = GITHUB_STATUS_BASE
        .get()
        .map_or("https://api.github.com", String::as_str);
    #[cfg(not(test))]
    let base = "https://api.github.com";
    let response = client
        .get(format!(
            "{base}/repos/{owner}/{repo}/commits/{sha}/status?per_page=100"
        ))
        .header(reqwest::header::AUTHORIZATION, authorization)
        .header(reqwest::header::USER_AGENT, "mcptools")
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .send()
        .await
        .map_err(|_| eyre!("GitHub status request failed"))?;
    let status = response.status();
    if !status.is_success() {
        return Err(eyre!(
            "GitHub status request failed: HTTP {status}; check commit statuses read scope"
        ));
    }
    response
        .json()
        .await
        .map_err(|_| eyre!("Invalid GitHub status response"))
}
