use crate::prelude::*;
use mcptools_core::{
    gateway::Upstream,
    gateway_status::Credential,
    oauth::{
        self, CallbackPort, ClientIdentity, ClientMetadataDocument, ClientStrategy,
        MetadataDocumentError, MetadataDocumentUrl, RedirectUri, RegistrationError, Tokens,
    },
};
use rand::TryRng;
use reqwest::Client;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Debug, clap::Parser)]
pub struct App {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, clap::Subcommand)]
enum Command {
    Login {
        #[arg(required_unless_present = "all", conflicts_with = "all")]
        name: Option<String>,
        #[arg(long)]
        all: bool,
    },
    Logout {
        name: String,
    },
    Status {
        #[arg(long)]
        json: bool,
        #[arg(long)]
        offline: bool,
    },
}

pub async fn run(app: App) -> Result<()> {
    let config =
        crate::config::optional()?.ok_or_else(|| eyre!("Missing gateway configuration"))?;
    let (name, login) = match app.command {
        Command::Login { name: None, .. } => {
            return super::status::login_all(&config.gateway).await
        }
        Command::Login {
            name: Some(name), ..
        } => (name, true),
        Command::Logout { name } => (name, false),
        Command::Status { json, offline } => {
            return super::status::report(&config.gateway, json, offline).await
        }
    };
    let upstream = config
        .gateway
        .upstreams
        .iter()
        .find(|upstream| upstream.prefix == name && upstream.auth.as_deref() == Some("oauth"))
        .ok_or_else(|| eyre!("Unknown OAuth upstream"))?;
    if login {
        login_upstream(upstream).await
    } else {
        match std::fs::remove_file(token_path(upstream)?) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err(eyre!("Cannot remove OAuth credentials")),
        }
        Ok(())
    }
}

fn client() -> Result<Client> {
    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|_| eyre!("Cannot create OAuth client"))
}

fn token_path(upstream: &Upstream) -> Result<PathBuf> {
    let root = std::env::var_os("XDG_DATA_HOME")
        .filter(|path| PathBuf::from(path).is_absolute())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .ok_or_else(|| eyre!("Cannot locate OAuth credentials"))?;
    Ok(root
        .join("mcptools/oauth")
        .join(format!("{}.json", upstream.prefix)))
}

pub fn load(upstream: &Upstream) -> Result<Tokens> {
    let bytes = std::fs::read(token_path(upstream)?).map_err(|_| login_error(upstream))?;
    let tokens: Tokens = serde_json::from_slice(&bytes).map_err(|_| login_error(upstream))?;
    if upstream
        .url
        .as_deref()
        .is_none_or(|url| !oauth::resource_matches(&tokens.resource, url))
        || oauth::safe_url(&tokens.token_endpoint).is_none()
        || tokens.access_token.is_empty()
    {
        return Err(login_error(upstream));
    }
    Ok(tokens)
}

fn save(upstream: &Upstream, tokens: &Tokens) -> Result<()> {
    let path = token_path(upstream)?;
    let parent = path
        .parent()
        .ok_or_else(|| eyre!("Cannot store OAuth credentials"))?;
    std::fs::create_dir_all(parent).map_err(|_| eyre!("Cannot store OAuth credentials"))?;
    let mut staged = tempfile::NamedTempFile::new_in(parent)
        .map_err(|_| eyre!("Cannot store OAuth credentials"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        staged
            .as_file()
            .set_permissions(std::fs::Permissions::from_mode(0o600))
            .map_err(|_| eyre!("Cannot protect OAuth credentials"))?;
    }
    serde_json::to_writer(&mut staged, tokens)
        .map_err(|_| eyre!("Cannot store OAuth credentials"))?;
    staged
        .as_file()
        .sync_all()
        .map_err(|_| eyre!("Cannot store OAuth credentials"))?;
    staged
        .persist(path)
        .map_err(|_| eyre!("Cannot store OAuth credentials"))?;
    Ok(())
}

#[derive(Debug)]
pub struct LoginRequired(String);

impl std::fmt::Display for LoginRequired {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&mcptools_core::gateway_status::login_required_message(
            &self.0,
        ))
    }
}

impl std::error::Error for LoginRequired {}

pub fn login_error(upstream: &Upstream) -> color_eyre::eyre::Report {
    color_eyre::eyre::Report::new(LoginRequired(upstream.prefix.clone()))
}

pub(super) fn credential(upstream: &Upstream) -> Credential {
    load(upstream).map_or(Credential::Missing, |tokens| Credential::Valid {
        expires_at: tokens.expires_at,
        refreshable: tokens
            .refresh_token
            .as_deref()
            .is_some_and(|token| !token.is_empty()),
    })
}

pub(super) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[derive(Debug, thiserror::Error)]
enum StatusOrTransport {
    #[error("HTTP status {0}")]
    Status(reqwest::StatusCode),
    #[error("request failed")]
    Transport,
    #[error("response too large")]
    TooLarge,
}

async fn bounded_body(
    mut response: reqwest::Response,
) -> std::result::Result<Vec<u8>, StatusOrTransport> {
    if !response.status().is_success() {
        return Err(StatusOrTransport::Status(response.status()));
    }
    if response
        .content_length()
        .is_some_and(|size| size > 1024 * 1024)
    {
        return Err(StatusOrTransport::TooLarge);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| StatusOrTransport::Transport)?
    {
        if bytes.len().saturating_add(chunk.len()) > 1024 * 1024 {
            return Err(StatusOrTransport::TooLarge);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

async fn json_response(response: reqwest::Response) -> Result<Value> {
    let bytes = bounded_body(response)
        .await
        .map_err(|failure| match failure {
            StatusOrTransport::Status(_) => eyre!("OAuth endpoint rejected request"),
            StatusOrTransport::TooLarge => eyre!("OAuth response too large"),
            StatusOrTransport::Transport => eyre!("OAuth response failed"),
        })?;
    serde_json::from_slice(&bytes).map_err(|_| eyre!("Invalid OAuth response"))
}

async fn get_json(client: &Client, url: &str) -> Result<Value> {
    let response = client
        .get(url)
        .send()
        .await
        .map_err(|_| eyre!("OAuth discovery failed"))?;
    json_response(response).await
}

fn random() -> String {
    let mut bytes = [0u8; 32];
    rand::rngs::SysRng
        .try_fill_bytes(&mut bytes)
        .expect("system randomness");
    oauth::verifier(&bytes)
}

pub(super) fn open_browser(url: &str) {
    #[cfg(not(test))]
    {
        let _ = std::process::Command::new(crate::open::opener())
            .arg(url)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
    #[cfg(test)]
    let _ = url;
}

pub(super) async fn login_upstream(upstream: &Upstream) -> Result<()> {
    let (url, finish) = begin_login(upstream).await?;
    std::println!("Open this URL to authorize: {url}");
    open_browser(&url);
    finish.await
}

async fn discover(client: &Client, resource: &str) -> Result<(oauth::ServerMetadata, String)> {
    let response = client
        .post(resource)
        .header("Accept", "application/json, text/event-stream")
        .json(&json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}))
        .send()
        .await
        .map_err(|_| eyre!("OAuth discovery failed"))?;
    if response.status() != reqwest::StatusCode::UNAUTHORIZED {
        return Err(eyre!("OAuth discovery requires an HTTP 401 challenge"));
    }
    let metadata_url = response
        .headers()
        .get_all(reqwest::header::WWW_AUTHENTICATE)
        .iter()
        .filter_map(|header| header.to_str().ok())
        .find_map(oauth::metadata_challenge)
        .ok_or_else(|| eyre!("Missing OAuth resource metadata"))?;
    let metadata_url =
        oauth::metadata_url(resource, &metadata_url).map_err(|error| eyre!(error))?;
    let metadata = get_json(client, metadata_url.as_str()).await?;
    let issuer_text = oauth::issuer(&metadata, resource).map_err(|error| eyre!(error))?;
    let resource = oauth::resource(&metadata, resource)
        .map_err(|error| eyre!(error))?
        .to_owned();
    let [discovery, openid] = oauth::discovery_urls(issuer_text).map_err(|error| eyre!(error))?;
    let server = match get_json(client, discovery.as_str()).await {
        Ok(server) => server,
        Err(_) => get_json(client, openid.as_str()).await?,
    };
    let server =
        oauth::ServerMetadata::parse(&server, issuer_text).map_err(|error| eyre!(error))?;
    Ok((server, resource))
}

#[derive(Debug, thiserror::Error)]
enum ClientIdentityError {
    #[error(transparent)]
    Registration(#[from] RegistrationError),
    #[error("OAuth registration failed ({0}); configure client_id for this upstream")]
    RegistrationHttp(StatusOrTransport),
    #[error("Cannot fetch the client metadata document ({0}); check that the client_metadata_url document is reachable")]
    DocumentFetch(StatusOrTransport),
    #[error(transparent)]
    Document(#[from] MetadataDocumentError),
}

#[cfg(test)]
pub(super) static DOCUMENT_ORIGIN: std::sync::OnceLock<reqwest::Url> = std::sync::OnceLock::new();

fn document_address(url: &MetadataDocumentUrl) -> reqwest::Url {
    #[cfg(test)]
    if let Some(origin) = DOCUMENT_ORIGIN.get() {
        let mut address = origin.clone();
        address.set_path(url.as_url().path());
        return address;
    }
    url.as_url().clone()
}

async fn client_identity(
    client: &Client,
    strategy: ClientStrategy,
    redirect: &RedirectUri,
) -> std::result::Result<ClientIdentity, ClientIdentityError> {
    match strategy {
        ClientStrategy::Configured(id) => Ok(ClientIdentity { id, secret: None }),
        ClientStrategy::Dynamic(endpoint) => {
            let response = client.post(endpoint.as_url().clone()).json(&json!({"client_name":"mcptools","redirect_uris":[redirect.to_string()],"grant_types":["authorization_code","refresh_token"],"response_types":["code"],"token_endpoint_auth_method":"none"})).send().await.map_err(|_| ClientIdentityError::RegistrationHttp(StatusOrTransport::Transport))?;
            let bytes = bounded_body(response)
                .await
                .map_err(ClientIdentityError::RegistrationHttp)?;
            let registered: Value =
                serde_json::from_slice(&bytes).map_err(|_| RegistrationError::NotJson)?;
            Ok(oauth::registered_client(&registered)?)
        }
        ClientStrategy::MetadataDocument(url) => {
            let response = client
                .get(document_address(&url))
                .send()
                .await
                .map_err(|_| ClientIdentityError::DocumentFetch(StatusOrTransport::Transport))?;
            let bytes = bounded_body(response)
                .await
                .map_err(ClientIdentityError::DocumentFetch)?;
            let document: Value =
                serde_json::from_slice(&bytes).map_err(|_| MetadataDocumentError::NotJson)?;
            ClientMetadataDocument::parse(&document, &url)?.allows(redirect)?;
            Ok(ClientIdentity {
                id: url.client_id(),
                secret: None,
            })
        }
    }
}

pub(super) async fn begin_login(
    upstream: &Upstream,
) -> Result<(
    String,
    impl std::future::Future<Output = Result<()>> + Send + 'static,
)> {
    let configured_secret = resolve_client_secret(upstream)?;
    let client = client()?;
    let resource = upstream
        .url
        .as_deref()
        .ok_or_else(|| eyre!("Missing OAuth resource"))?;
    let (server, resource) = match oauth::ServerMetadata::fixed(upstream) {
        Some(server) => (server, resource.to_owned()),
        None => discover(&client, resource).await?,
    };
    let strategy = oauth::client_strategy(upstream, &server)?;
    let port = match oauth::callback_port(upstream, &strategy) {
        CallbackPort::Ephemeral => 0,
        CallbackPort::Fixed(port) => port,
    };
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port))
        .await
        .map_err(|_| eyre!("Cannot bind OAuth callback port {port} on 127.0.0.1"))?;
    let redirect = oauth::redirect_uri(upstream, listener.local_addr()?.port())?;
    let redirect_text = match &strategy {
        ClientStrategy::Configured(_) => upstream.redirect_uri.clone(),
        ClientStrategy::Dynamic(_) | ClientStrategy::MetadataDocument(_) => None,
    }
    .unwrap_or_else(|| redirect.to_string());
    let identity = client_identity(&client, strategy, &redirect).await?;
    let client_auth = server
        .client_auth(upstream.client_secret.is_some() || identity.secret.is_some())
        .map_err(|error| eyre!(error))?;
    let verifier = random();
    let state = random();
    let url = server
        .authorization_url(
            identity.id.as_ref(),
            &redirect_text,
            &state,
            &verifier,
            oauth::resource_indicator(upstream, &resource),
            &upstream.scopes,
            &upstream.auth_params,
        )
        .map_err(|error| eyre!(error))?;
    let upstream = upstream.clone();
    let url = url.to_string();
    let finish = async move {
        let code = tokio::time::timeout(Duration::from_secs(180), async {
            loop {
                let (mut socket, _) = listener
                    .accept()
                    .await
                    .map_err(|_| eyre!("OAuth callback failed"))?;
                let mut bytes = [0u8; 8192];
                let size =
                    match tokio::time::timeout(Duration::from_secs(3), socket.read(&mut bytes))
                        .await
                    {
                        Ok(Ok(size)) => size,
                        _ => continue,
                    };
                let request = String::from_utf8_lossy(&bytes[..size]);
                let target = request
                    .lines()
                    .next()
                    .and_then(|line| line.strip_prefix("GET "))
                    .and_then(|line| line.split_once(' '))
                    .map(|(target, _)| target);
                let (code, response) = oauth::callback_response(
                    &upstream.prefix,
                    target.unwrap_or_default(),
                    &state,
                    redirect.as_url().path(),
                );
                let _ = socket.write_all(response.as_bytes()).await;
                if let Some(code) = code {
                    break Ok::<_, color_eyre::eyre::Report>(code);
                }
            }
        })
        .await
        .map_err(|_| eyre!("OAuth callback timed out"))??;
        let tokens = Tokens {
            access_token: String::new(),
            refresh_token: None,
            client_id: identity.id.into(),
            client_secret: identity.secret.map(String::from),
            client_auth,
            token_endpoint: server.token_endpoint,
            resource: resource.clone(),
            expires_at: None,
        };
        let mut form = vec![
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("redirect_uri", redirect_text.as_str()),
            ("code_verifier", verifier.as_str()),
        ];
        form.extend(
            oauth::resource_indicator(&upstream, &resource).map(|resource| ("resource", resource)),
        );
        let response = token_request(&client, configured_secret.as_deref(), &tokens, form)
            .send()
            .await
            .map_err(|_| eyre!("OAuth token request failed"))?;
        let value = json_response(response).await?;
        let tokens = tokens
            .updated(&value, now())
            .map_err(|error| eyre!(error))?;
        save(&upstream, &tokens)?;
        Ok(())
    };
    Ok((url, finish))
}

fn token_request<'a>(
    client: &Client,
    configured_secret: Option<&'a str>,
    tokens: &'a Tokens,
    mut form: Vec<(&'a str, &'a str)>,
) -> reqwest::RequestBuilder {
    let secret = configured_secret.or(tokens.client_secret.as_deref());
    let mut request = client.post(&tokens.token_endpoint);
    match (tokens.client_auth, secret) {
        (oauth::ClientAuth::Basic, Some(secret)) => {
            request = request.header(
                reqwest::header::AUTHORIZATION,
                oauth::basic_authorization(&tokens.client_id, secret),
            );
        }
        (_, secret) => {
            form.push(("client_id", &tokens.client_id));
            if let Some(secret) = secret {
                form.push(("client_secret", secret));
            }
        }
    }
    request.form(&form)
}

pub async fn refresh(upstream: &Upstream, tokens: &mut Tokens) -> Result<()> {
    let configured_secret = resolve_client_secret(upstream)?;
    let refresh_token = tokens
        .refresh_token
        .as_deref()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| login_error(upstream))?;
    let mut form = vec![
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh_token),
    ];
    form.extend(
        oauth::resource_indicator(upstream, &tokens.resource)
            .map(|resource| ("resource", resource)),
    );
    if let Some(redirect) = &upstream.redirect_uri {
        form.push(("redirect_uri", redirect));
    }
    let response = token_request(&client()?, configured_secret.as_deref(), tokens, form)
        .send()
        .await
        .map_err(|_| login_error(upstream))?;
    let value = json_response(response)
        .await
        .map_err(|_| login_error(upstream))?;
    *tokens = tokens
        .updated(&value, now())
        .map_err(|_| login_error(upstream))?;
    save(upstream, tokens).map_err(|_| login_error(upstream))?;
    Ok(())
}

pub(super) fn resolve_client_secret(upstream: &Upstream) -> Result<Option<String>> {
    let mut environment = std::collections::BTreeMap::new();
    if let Some(secret) = &upstream.client_secret {
        let template =
            mcptools_core::gateway::EnvTemplate::parse(secret).map_err(|reason| eyre!(reason))?;
        for name in template.variables() {
            if let Ok(value) = std::env::var(name) {
                environment.insert(name.to_owned(), value);
            }
        }
    }
    Ok(oauth::resolve_client_secret(upstream, &environment)?)
}
