use base64::{
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
    Engine,
};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

#[derive(Clone, Deserialize, Serialize)]
pub struct Tokens {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub client_id: String,
    pub client_secret: Option<String>,
    #[serde(default)]
    pub client_auth: ClientAuth,
    pub token_endpoint: String,
    pub resource: String,
    pub expires_at: Option<u64>,
}

impl Tokens {
    pub fn updated(&self, value: &Value, now: u64) -> Result<Self, &'static str> {
        if value.get("ok").is_some_and(|ok| ok != true)
            || !(field(value, "token_type")?.eq_ignore_ascii_case("bearer")
                || value["ok"] == true && value["token_type"] == "user")
        {
            return Err("Invalid OAuth token");
        }
        Ok(Self {
            access_token: field(value, "access_token")?.to_owned(),
            refresh_token: value["refresh_token"]
                .as_str()
                .map(str::to_owned)
                .or_else(|| self.refresh_token.clone()),
            expires_at: value["expires_in"]
                .as_u64()
                .map(|seconds| now.saturating_add(seconds)),
            ..self.clone()
        })
    }

    pub fn expired(&self, now: u64) -> bool {
        self.expires_at.is_some_and(|expiry| expiry <= now)
    }

    pub fn secrets(&self) -> Vec<String> {
        let headers = std::collections::BTreeMap::from([(
            "Authorization".to_owned(),
            format!("Bearer {}", self.access_token),
        )]);
        let mut secrets = crate::gateway::http_secrets(&headers);
        secrets.extend(
            [
                &Some(self.access_token.clone()),
                &self.refresh_token,
                &self.client_secret,
            ]
            .into_iter()
            .filter_map(|value| value.as_ref())
            .filter(|value| !value.is_empty())
            .cloned(),
        );
        secrets.sort();
        secrets.dedup();
        secrets
    }
}

#[derive(Clone, Copy, Default, Deserialize, Serialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ClientAuth {
    #[default]
    Post,
    Basic,
}

pub fn basic_authorization(client_id: &str, secret: &str) -> String {
    let encode = |value: &str| {
        urlencoding::encode(value)
            .replace("%20", "+")
            .replace('~', "%7E")
            .replace("%2A", "*")
    };
    format!(
        "Basic {}",
        STANDARD.encode(format!("{}:{}", encode(client_id), encode(secret)))
    )
}

pub fn validate_settings(upstream: &crate::gateway::Upstream) -> Result<(), &'static str> {
    if upstream.client_secret.is_some() && upstream.client_id.is_none() {
        return Err("oauth client_secret requires client_id");
    }
    if upstream.client_secret.as_deref().is_some_and(str::is_empty) {
        return Err("oauth client_secret must be nonempty");
    }
    if upstream.redirect_port == Some(0) {
        return Err("oauth redirect_port must be 1-65535");
    }
    if let Some(redirect) = &upstream.redirect_uri {
        if upstream.redirect_port.is_none() {
            return Err("oauth redirect_uri requires redirect_port");
        }
        if safe_url(redirect).is_none_or(|url| url.scheme() != "https" || url.query().is_some()) {
            return Err("oauth redirect_uri must use HTTPS without credentials, query or fragment");
        }
    }
    validate_static_endpoints(upstream)?;
    if upstream.auth_params.keys().any(|key| {
        key.is_empty()
            || OWNED_AUTH_PARAMS
                .iter()
                .any(|owned| key.eq_ignore_ascii_case(owned))
    }) {
        return Err("oauth auth_params must not be empty or override mcptools parameters");
    }
    client_metadata_url(upstream).map_err(|error| match error {
        MetadataUrlError::Invalid => {
            "oauth client_metadata_url must be a URL without credentials or fragment"
        }
        MetadataUrlError::NotHttps => "oauth client_metadata_url must use HTTPS",
        MetadataUrlError::RootPath => "oauth client_metadata_url must have a path",
        MetadataUrlError::RequiresOAuth => "oauth client_metadata_url requires auth = oauth",
        MetadataUrlError::ConflictsWithClientId => {
            "oauth client_metadata_url cannot be set with client_id"
        }
    })?;
    Ok(())
}

const OWNED_AUTH_PARAMS: [&str; 8] = [
    "response_type",
    "client_id",
    "redirect_uri",
    "state",
    "code_challenge",
    "code_challenge_method",
    "scope",
    "resource",
];

fn validate_static_endpoints(upstream: &crate::gateway::Upstream) -> Result<(), &'static str> {
    let (authorization, token) = match (&upstream.authorization_endpoint, &upstream.token_endpoint)
    {
        (None, None) => return Ok(()),
        (Some(authorization), Some(token)) => (authorization, token),
        _ => return Err("oauth authorization_endpoint and token_endpoint must be set together"),
    };
    if upstream.client_id.is_none() {
        return Err("oauth static endpoints require client_id");
    }
    if [authorization, token].into_iter().any(|endpoint| {
        safe_url(endpoint).is_none_or(|url| url.scheme() != "https" && !is_loopback(&url))
    }) {
        return Err("oauth authorization_endpoint and token_endpoint must use HTTPS");
    }
    Ok(())
}

pub fn resource_indicator<'a>(
    upstream: &crate::gateway::Upstream,
    resource: &'a str,
) -> Option<&'a str> {
    upstream
        .authorization_endpoint
        .is_none()
        .then_some(resource)
}

pub fn resolve_client_secret(
    upstream: &crate::gateway::Upstream,
    environment: &std::collections::BTreeMap<String, String>,
) -> Result<Option<String>, crate::gateway::Error> {
    upstream.client_secret.as_deref().map(|secret| {
        let template = crate::gateway::EnvTemplate::parse(secret).map_err(|reason| {
            crate::gateway::Error(format!("upstream {} client_secret: {reason}", upstream.prefix))
        })?;
        template.resolve(environment).map_err(|variable| {
            crate::gateway::Error(format!("upstream {} client_secret: environment variable {variable} is unset, empty or not Unicode", upstream.prefix))
        })
    }).transpose()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RedirectUri(Url);

impl RedirectUri {
    pub fn as_url(&self) -> &Url {
        &self.0
    }
}

impl std::fmt::Display for RedirectUri {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.0.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum RedirectUriError {
    #[error("Invalid OAuth redirect URI; set redirect_uri to an HTTPS URL")]
    Invalid,
}

pub fn redirect_uri(
    upstream: &crate::gateway::Upstream,
    bound_port: u16,
) -> Result<RedirectUri, RedirectUriError> {
    let text = upstream
        .redirect_uri
        .clone()
        .unwrap_or_else(|| format!("http://127.0.0.1:{bound_port}/callback"));
    safe_url(&text)
        .map(RedirectUri)
        .ok_or(RedirectUriError::Invalid)
}

pub const DEFAULT_CLIENT_METADATA_URL: &str =
    "https://mcptools.cloudbridge.uy/oauth/client-metadata.json";
pub const METADATA_REDIRECT_PORT: u16 = 33418;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientId(String);

impl AsRef<str> for ClientId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl From<ClientId> for String {
    fn from(id: ClientId) -> Self {
        id.0
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct ClientSecret(String);

impl std::fmt::Debug for ClientSecret {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("ClientSecret(<redacted>)")
    }
}

impl From<ClientSecret> for String {
    fn from(secret: ClientSecret) -> Self {
        secret.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistrationEndpoint(Url);

impl RegistrationEndpoint {
    pub fn as_url(&self) -> &Url {
        &self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum MetadataUrlError {
    #[error("oauth client_metadata_url must be a URL without credentials or fragment")]
    Invalid,
    #[error("oauth client_metadata_url must use HTTPS")]
    NotHttps,
    #[error("oauth client_metadata_url must have a path")]
    RootPath,
    #[error("oauth client_metadata_url requires auth = oauth")]
    RequiresOAuth,
    #[error("oauth client_metadata_url cannot be set with client_id")]
    ConflictsWithClientId,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetadataDocumentUrl(Url);

impl MetadataDocumentUrl {
    pub fn parse(text: &str) -> Result<Self, MetadataUrlError> {
        let url = Url::parse(text).map_err(|_| MetadataUrlError::Invalid)?;
        if url.scheme() != "https" {
            return Err(MetadataUrlError::NotHttps);
        }
        let url = safe_url(url.as_str()).ok_or(MetadataUrlError::Invalid)?;
        if url.path() == "/" {
            return Err(MetadataUrlError::RootPath);
        }
        Ok(Self(url))
    }

    pub fn as_url(&self) -> &Url {
        &self.0
    }

    pub fn client_id(&self) -> ClientId {
        ClientId(self.0.to_string())
    }
}

impl std::fmt::Display for MetadataDocumentUrl {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.0.as_str())
    }
}

pub fn client_metadata_url(
    upstream: &crate::gateway::Upstream,
) -> Result<Option<MetadataDocumentUrl>, MetadataUrlError> {
    let Some(text) = &upstream.client_metadata_url else {
        return Ok(None);
    };
    if upstream.auth.as_deref() != Some("oauth") {
        return Err(MetadataUrlError::RequiresOAuth);
    }
    if upstream.client_id.is_some() {
        return Err(MetadataUrlError::ConflictsWithClientId);
    }
    MetadataDocumentUrl::parse(text).map(Some)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientStrategy {
    Configured(ClientId),
    Dynamic(RegistrationEndpoint),
    MetadataDocument(MetadataDocumentUrl),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ClientStrategyError {
    #[error("Configure client_id for this upstream or use an authorization server with dynamic client registration or client ID metadata documents")]
    NoClientRoute,
}

pub fn client_strategy(
    upstream: &crate::gateway::Upstream,
    server: &ServerMetadata,
) -> Result<ClientStrategy, ClientStrategyError> {
    if let Some(id) = &upstream.client_id {
        return Ok(ClientStrategy::Configured(ClientId(id.clone())));
    }
    if let Some(endpoint) = &server.registration_endpoint {
        return Ok(ClientStrategy::Dynamic(endpoint.clone()));
    }
    if !server.metadata_document_supported {
        return Err(ClientStrategyError::NoClientRoute);
    }
    client_metadata_url(upstream)
        .and_then(|url| {
            url.map_or_else(
                || MetadataDocumentUrl::parse(DEFAULT_CLIENT_METADATA_URL),
                Ok,
            )
        })
        .map(ClientStrategy::MetadataDocument)
        .map_err(|_| ClientStrategyError::NoClientRoute)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallbackPort {
    Ephemeral,
    Fixed(u16),
}

pub fn callback_port(
    upstream: &crate::gateway::Upstream,
    strategy: &ClientStrategy,
) -> CallbackPort {
    match (upstream.redirect_port, strategy) {
        (Some(port), _) => CallbackPort::Fixed(port),
        (None, ClientStrategy::MetadataDocument(_)) => CallbackPort::Fixed(METADATA_REDIRECT_PORT),
        (None, ClientStrategy::Configured(_) | ClientStrategy::Dynamic(_)) => {
            CallbackPort::Ephemeral
        }
    }
}

#[derive(Debug)]
pub struct ClientMetadataDocument {
    pub client_id: MetadataDocumentUrl,
    pub redirect_uris: Vec<RedirectUri>,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum MetadataDocumentError {
    #[error("The client metadata document is not a JSON object; check client_metadata_url")]
    NotJson,
    #[error("The client metadata document has no client_id; check client_metadata_url")]
    MissingClientId,
    #[error("The client metadata document client_id {found:?} does not equal its URL {expected}; fix the document or client_metadata_url")]
    ClientIdMismatch {
        expected: MetadataDocumentUrl,
        found: String,
    },
    #[error(
        "The client metadata document does not list the redirect URI {redirect} (listed: {}); set redirect_port to a listed port or use another client_metadata_url",
        .listed.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ")
    )]
    RedirectNotListed {
        redirect: RedirectUri,
        listed: Vec<RedirectUri>,
    },
}

impl ClientMetadataDocument {
    pub fn parse(value: &Value, url: &MetadataDocumentUrl) -> Result<Self, MetadataDocumentError> {
        if !value.is_object() {
            return Err(MetadataDocumentError::NotJson);
        }
        let found =
            field(value, "client_id").map_err(|_| MetadataDocumentError::MissingClientId)?;
        if found != url.0.as_str() {
            return Err(MetadataDocumentError::ClientIdMismatch {
                expected: url.clone(),
                found: found.to_owned(),
            });
        }
        Ok(Self {
            client_id: url.clone(),
            redirect_uris: value["redirect_uris"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter_map(safe_url)
                .map(RedirectUri)
                .collect(),
        })
    }

    pub fn allows(&self, redirect: &RedirectUri) -> Result<(), MetadataDocumentError> {
        if self.redirect_uris.contains(redirect) {
            return Ok(());
        }
        Err(MetadataDocumentError::RedirectNotListed {
            redirect: redirect.clone(),
            listed: self.redirect_uris.clone(),
        })
    }
}

#[derive(Debug, PartialEq)]
pub enum RefreshAction {
    Send,
    Refresh,
    Login,
}

pub fn refresh_action(
    tokens: Option<&Tokens>,
    now: u64,
    status: Option<u16>,
    refreshed: bool,
) -> RefreshAction {
    let Some(tokens) = tokens else {
        return RefreshAction::Send;
    };
    if !match status {
        Some(status) => status == 401,
        None => tokens.expired(now),
    } {
        return RefreshAction::Send;
    }
    if refreshed || tokens.refresh_token.as_deref().is_none_or(str::is_empty) {
        return RefreshAction::Login;
    }
    RefreshAction::Refresh
}

fn field<'a>(value: &'a Value, name: &str) -> Result<&'a str, &'static str> {
    value
        .get(name)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or("Invalid OAuth metadata")
}

fn endpoint(value: &Value, name: &str, issuer: &Url) -> Result<String, &'static str> {
    let url = safe_url(field(value, name)?).ok_or("Invalid OAuth endpoint")?;
    if issuer.scheme() == "https" && url.scheme() != "https" {
        return Err("Invalid OAuth endpoint");
    }
    Ok(url.to_string())
}

pub fn metadata_url(resource: &str, metadata: &str) -> Result<Url, &'static str> {
    let resource = safe_url(resource).ok_or("Invalid OAuth resource")?;
    let metadata = safe_url(metadata).ok_or("Invalid OAuth metadata URL")?;
    if resource.scheme() == "https" && metadata.scheme() != "https" {
        return Err("Invalid OAuth metadata URL");
    }
    Ok(metadata)
}

pub fn resource_matches(resource: &str, upstream: &str) -> bool {
    let (Some(resource), Some(upstream)) = (safe_url(resource), safe_url(upstream)) else {
        return false;
    };
    resource.scheme() == upstream.scheme()
        && resource.host() == upstream.host()
        && resource.port_or_known_default() == upstream.port_or_known_default()
        && upstream
            .path()
            .strip_prefix(resource.path())
            .is_some_and(|suffix| {
                suffix.is_empty() || resource.path().ends_with('/') || suffix.starts_with('/')
            })
}

pub fn resource<'a>(metadata: &'a Value, upstream: &str) -> Result<&'a str, &'static str> {
    let resource = field(metadata, "resource")?;
    if !resource_matches(resource, upstream) {
        return Err("OAuth resource mismatch");
    }
    Ok(resource)
}

pub fn issuer<'a>(metadata: &'a Value, upstream: &str) -> Result<&'a str, &'static str> {
    resource(metadata, upstream)?;
    let text = metadata["authorization_servers"]
        .as_array()
        .and_then(|values| values.first())
        .and_then(Value::as_str)
        .ok_or("Missing OAuth issuer")?;
    let issuer = safe_url(text)
        .filter(|url| url.query().is_none())
        .ok_or("Invalid OAuth issuer")?;
    if safe_url(upstream).ok_or("Invalid OAuth resource")?.scheme() == "https"
        && issuer.scheme() != "https"
    {
        return Err("Invalid OAuth issuer");
    }
    Ok(text)
}

pub fn discovery_urls(issuer: &str) -> Result<[Url; 2], &'static str> {
    let issuer = safe_url(issuer)
        .filter(|url| url.query().is_none())
        .ok_or("Invalid OAuth issuer")?;
    let path = issuer.path().trim_end_matches('/');
    let mut oauth = issuer.clone();
    oauth.set_path(&format!("/.well-known/oauth-authorization-server{path}"));
    let mut openid = issuer.clone();
    openid.set_path(&format!("{path}/.well-known/openid-configuration"));
    Ok([oauth, openid])
}

#[derive(Debug)]
pub struct ServerMetadata {
    authorization_endpoint: String,
    pub token_endpoint: String,
    registration_endpoint: Option<RegistrationEndpoint>,
    metadata_document_supported: bool,
    auth_methods: Option<Vec<String>>,
}

impl ServerMetadata {
    pub fn parse(value: &Value, issuer_text: &str) -> Result<Self, &'static str> {
        if field(value, "issuer")? != issuer_text {
            return Err("OAuth issuer mismatch");
        }
        let issuer = safe_url(issuer_text).ok_or("Invalid OAuth issuer")?;
        Ok(Self {
            authorization_endpoint: endpoint(value, "authorization_endpoint", &issuer)?,
            token_endpoint: endpoint(value, "token_endpoint", &issuer)?,
            registration_endpoint: value
                .get("registration_endpoint")
                .map(|_| {
                    endpoint(value, "registration_endpoint", &issuer).and_then(|url| {
                        safe_url(&url)
                            .map(RegistrationEndpoint)
                            .ok_or("Invalid OAuth endpoint")
                    })
                })
                .transpose()?,
            metadata_document_supported: value["client_id_metadata_document_supported"] == true,
            auth_methods: value
                .get("token_endpoint_auth_methods_supported")
                .map(|methods| {
                    serde_json::from_value(methods.clone())
                        .map_err(|_| "Invalid OAuth authentication methods")
                })
                .transpose()?,
        })
    }

    pub fn fixed(upstream: &crate::gateway::Upstream) -> Option<Self> {
        Some(Self {
            authorization_endpoint: upstream.authorization_endpoint.clone()?,
            token_endpoint: upstream.token_endpoint.clone()?,
            registration_endpoint: None,
            metadata_document_supported: false,
            auth_methods: None,
        })
    }

    pub fn client_auth(&self, has_secret: bool) -> Result<ClientAuth, &'static str> {
        let Some(methods) = self.auth_methods.as_ref().filter(|_| has_secret) else {
            return Ok(ClientAuth::Post);
        };
        if methods.iter().any(|method| method == "client_secret_post") {
            Ok(ClientAuth::Post)
        } else if methods.iter().any(|method| method == "client_secret_basic") {
            Ok(ClientAuth::Basic)
        } else {
            Err("Unsupported OAuth client authentication method")
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn authorization_url(
        &self,
        client_id: &str,
        redirect: &str,
        state: &str,
        verifier: &str,
        resource: Option<&str>,
        scopes: &[String],
        extra: &std::collections::BTreeMap<String, String>,
    ) -> Result<Url, &'static str> {
        let mut url = Url::parse(&self.authorization_endpoint)
            .map_err(|_| "Invalid OAuth authorization endpoint")?;
        url.query_pairs_mut()
            .append_pair("response_type", "code")
            .append_pair("client_id", client_id)
            .append_pair("redirect_uri", redirect)
            .append_pair("state", state)
            .append_pair("code_challenge", &challenge(verifier))
            .append_pair("code_challenge_method", "S256");
        if let Some(resource) = resource {
            url.query_pairs_mut().append_pair("resource", resource);
        }
        if !scopes.is_empty() {
            url.query_pairs_mut()
                .append_pair("scope", &scopes.join(" "));
        }
        url.query_pairs_mut().extend_pairs(extra);
        Ok(url)
    }
}

#[derive(Debug)]
pub struct ClientIdentity {
    pub id: ClientId,
    pub secret: Option<ClientSecret>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum RegistrationError {
    #[error(
        "OAuth client registration returned invalid JSON; configure client_id for this upstream"
    )]
    NotJson,
    #[error(
        "OAuth client registration returned no client_id; configure client_id for this upstream"
    )]
    MissingClientId,
    #[error("OAuth client registration returned no client_secret; configure client_id and client_secret for this upstream")]
    MissingClientSecret,
    #[error(
        "Unsupported OAuth client authentication method; configure client_id for this upstream"
    )]
    UnsupportedAuthMethod,
}

pub fn registered_client(value: &Value) -> Result<ClientIdentity, RegistrationError> {
    if !value.is_object() {
        return Err(RegistrationError::NotJson);
    }
    let id = field(value, "client_id").map_err(|_| RegistrationError::MissingClientId)?;
    let secret = match value["token_endpoint_auth_method"]
        .as_str()
        .unwrap_or("none")
    {
        "none" => None,
        "client_secret_post" => Some(ClientSecret(
            field(value, "client_secret")
                .map_err(|_| RegistrationError::MissingClientSecret)?
                .to_owned(),
        )),
        _ => return Err(RegistrationError::UnsupportedAuthMethod),
    };
    Ok(ClientIdentity {
        id: ClientId(id.to_owned()),
        secret,
    })
}

pub fn verifier(bytes: &[u8; 32]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

fn is_loopback(url: &Url) -> bool {
    url.host_str().is_some_and(|host| {
        host == "localhost"
            || host
                .trim_matches(['[', ']'])
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())
    })
}

pub fn safe_url(text: &str) -> Option<Url> {
    let url = Url::parse(text).ok()?;
    (url.host().is_some()
        && (url.scheme() == "https" || url.scheme() == "http" && is_loopback(&url))
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none())
    .then_some(url)
}

pub fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

pub fn callback(target: &str, state: &str, path: &str) -> Option<String> {
    callback_result(target, state, path).ok()
}

fn callback_result(target: &str, state: &str, path: &str) -> Result<String, &'static str> {
    if target.split('?').next() != Some(path) {
        return Err("Invalid callback path");
    }
    let url =
        Url::parse(&format!("http://127.0.0.1{target}")).map_err(|_| "Invalid callback request")?;
    if url.path() != path || url.fragment().is_some() {
        return Err("Invalid callback request");
    }
    let values: Vec<_> = url.query_pairs().collect();
    let states: Vec<_> = values.iter().filter(|(key, _)| key == "state").collect();
    let codes: Vec<_> = values.iter().filter(|(key, _)| key == "code").collect();
    if states.len() != 1 || states[0].1 != state {
        return Err("State mismatch");
    }
    if values.iter().any(|(key, _)| key == "error") {
        return Err("Authorization was declined by the provider");
    }
    if codes.len() != 1 || codes[0].1.is_empty() {
        return Err("Missing authorization code");
    }
    Ok(codes[0].1.to_string())
}

pub fn callback_response(
    prefix: &str,
    target: &str,
    state: &str,
    path: &str,
) -> (Option<String>, String) {
    let result = callback_result(target, state, path);
    let prefix = escape_html(prefix);
    let (status, title, message) = match &result {
        Ok(_) => (
            "200 OK",
            "Signed in",
            format!("You are signed in to {prefix}. You can close this window."),
        ),
        Err(reason) => (
            "400 Bad Request",
            "Sign-in failed",
            format!("{reason}. Please re-run <code>mcptools gateway login {prefix}</code>."),
        ),
    };
    let body = format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>{title} - mcptools</title><style>body{{font:1rem/1.6 system-ui,sans-serif;background:#f4f6f8;color:#17212b;margin:0;padding:2rem}}main{{max-width:32rem;margin:10vh auto;background:#fff;padding:2rem;border-radius:1rem;box-shadow:0 2px 12px #0001}}h1{{font-size:1.5rem;margin-top:0}}code{{overflow-wrap:anywhere}}</style></head><body><main><h1>{title}</h1><p>{message}</p></main></body></html>"
    );
    let response = format!("HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
    (result.ok(), response)
}

fn escape_html(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

pub fn metadata_challenge(header: &str) -> Option<String> {
    let regex = regex::Regex::new(r#"(?i)(?:^|[,\s])resource_metadata\s*=\s*\"([^\"]+)\""#).ok()?;
    let value = regex.captures(header)?.get(1)?.as_str();
    safe_url(value).map(|url| url.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn callback_success_page_escapes_prefix_and_counts_bytes() {
        let (code, response) = callback_response(
            "<x>é",
            "/callback?state=state-secret&code=code-secret",
            "state-secret",
            "/callback",
        );
        assert_eq!(code.as_deref(), Some("code-secret"));
        let (headers, body) = response.split_once("\r\n\r\n").unwrap();
        assert!(body.contains("You are signed in to &lt;x&gt;é"));
        assert!(body.contains("You can close this window."));
        assert!(headers.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(headers.contains("Content-Type: text/html; charset=utf-8"));
        assert!(headers.contains(&format!("Content-Length: {}\r\n", body.len())));
        for secret in ["code-secret", "state-secret", "<x>"] {
            assert!(!body.contains(secret));
        }
        assert!(body.contains("<style>"));
        assert!(!body.contains("<script"));
    }

    #[test]
    fn callback_error_pages_explain_without_echoing_secrets() {
        for (query, reason) in [
            ("state=wrong-state&code=code-secret", "State mismatch"),
            ("state=state-secret&code=code-secret&error=provider-secret&error_description=description-secret", "Authorization was declined by the provider"),
            ("state=state-secret", "Missing authorization code"),
        ] {
            let (code, response) = callback_response("<x>", &format!("/callback?{query}"), "state-secret", "/callback");
            let (headers, body) = response.split_once("\r\n\r\n").unwrap();
            assert!(body.contains(reason), "{reason}: {body}");
            assert!(code.is_none());
            assert!(headers.starts_with("HTTP/1.1 400 Bad Request\r\n"));
            assert!(headers.contains("Content-Type: text/html; charset=utf-8"));
            assert!(headers.contains(&format!("Content-Length: {}\r\n", body.len())));
            assert!(body.contains("mcptools gateway login &lt;x&gt;"));
            for secret in ["code-secret", "state-secret", "wrong-state", "provider-secret", "description-secret", "<x>"] {
                assert!(!body.contains(secret));
            }
        }
    }

    #[test]
    fn html_escaping_covers_markup_and_quotes() {
        assert_eq!(escape_html("<x> & \"'é"), "&lt;x&gt; &amp; &quot;&#39;é");
    }

    fn tokens() -> Tokens {
        Tokens {
            access_token: "access-secret-value".into(),
            refresh_token: Some("refresh-secret-value".into()),
            client_id: "client".into(),
            client_secret: Some("tiny".into()),
            client_auth: ClientAuth::Post,
            token_endpoint: "https://example.com/token".into(),
            resource: "https://example.com/mcp".into(),
            expires_at: Some(42),
        }
    }

    #[test]
    fn refresh_decisions_bound_retries_and_require_refresh_credentials() {
        let mut tokens = tokens();
        for (now, status, refreshed, expected) in [
            (41, None, false, RefreshAction::Send),
            (42, None, false, RefreshAction::Refresh),
            (41, Some(401), false, RefreshAction::Refresh),
            (41, Some(401), true, RefreshAction::Login),
            (42, Some(401), true, RefreshAction::Login),
            (42, Some(200), true, RefreshAction::Send),
            (42, Some(500), false, RefreshAction::Send),
        ] {
            assert_eq!(
                refresh_action(Some(&tokens), now, status, refreshed),
                expected
            );
        }
        tokens.refresh_token = None;
        assert_eq!(
            refresh_action(Some(&tokens), 42, None, false),
            RefreshAction::Login
        );
        assert_eq!(
            refresh_action(None, 42, Some(401), false),
            RefreshAction::Send
        );
    }

    #[test]
    fn resource_metadata_accepts_same_origin_path_segment_prefixes() {
        for resource in [
            "https://mcp.slack.com/mcp",
            "https://mcp.slack.com",
            "https://mcp.slack.com/",
        ] {
            let metadata = serde_json::json!({"resource":resource,"authorization_servers":["https://mcp.slack.com"]});
            assert_eq!(
                issuer(&metadata, "https://mcp.slack.com/mcp"),
                Ok("https://mcp.slack.com"),
                "resource: {resource}"
            );
        }
        for resource in ["https://example.com/api", "https://example.com/api/"] {
            let metadata = serde_json::json!({"resource":resource,"authorization_servers":["https://example.com"]});
            assert_eq!(
                issuer(&metadata, "https://example.com/api/mcp"),
                Ok("https://example.com"),
                "resource: {resource}"
            );
        }
    }

    #[test]
    fn resource_metadata_rejects_partial_segments_and_other_origins() {
        for resource in [
            "https://mcp.slack.com/m",
            "https://mcp.slack.com/mcp/child",
            "https://other.example/mcp",
            "https://mcp.slack.com:8443/mcp",
            "http://mcp.slack.com/mcp",
        ] {
            let metadata = serde_json::json!({"resource":resource,"authorization_servers":["https://mcp.slack.com"]});
            assert_eq!(
                issuer(&metadata, "https://mcp.slack.com/mcp"),
                Err("OAuth resource mismatch"),
                "resource: {resource}"
            );
        }
    }

    #[test]
    fn metadata_authorization_and_token_decisions_are_pure() {
        let metadata = serde_json::json!({"resource":"https://example.com/mcp", "authorization_servers":["https://example.com/tenant"]});
        let issuer = issuer(&metadata, "https://example.com/mcp").unwrap();
        let [oauth, oidc] = discovery_urls(issuer).unwrap();
        assert_eq!(
            oauth.as_str(),
            "https://example.com/.well-known/oauth-authorization-server/tenant"
        );
        assert_eq!(
            oidc.as_str(),
            "https://example.com/tenant/.well-known/openid-configuration"
        );
        assert!(metadata_url("https://example.com/mcp", "http://127.0.0.1/meta").is_err());
        let server = serde_json::json!({"issuer":issuer,"authorization_endpoint":"https://example.com/authorize","token_endpoint":"https://example.com/token"});
        let parsed = ServerMetadata::parse(&server, issuer).unwrap();
        let unconfigured = oauth_upstream(serde_json::json!({}));
        assert!(client_strategy(&unconfigured, &parsed)
            .unwrap_err()
            .to_string()
            .contains("client_id"));
        assert!(ServerMetadata::parse(&server, "https://other.example").is_err());
        let verifier = verifier(&[0; 32]);
        assert_eq!(verifier.len(), 43);
        let url = parsed
            .authorization_url(
                "client",
                "http://127.0.0.1/callback",
                "state",
                &verifier,
                Some("https://example.com/mcp"),
                &["read".into(), "write".into()],
                &Default::default(),
            )
            .unwrap();
        let params: std::collections::BTreeMap<_, _> = url.query_pairs().into_owned().collect();
        assert_eq!(params["scope"], "read write");
        assert_eq!(params["code_challenge"], challenge(&verifier));
        let tokens = tokens();
        let updated = tokens
            .updated(
                &serde_json::json!({"token_type":"bEaReR","access_token":"new","expires_in":10}),
                50,
            )
            .unwrap();
        assert_eq!(updated.expires_at, Some(60));
        assert_eq!(updated.refresh_token, tokens.refresh_token);
        assert!(tokens
            .updated(
                &serde_json::json!({"token_type":"Basic","access_token":"new"}),
                50
            )
            .is_err());
        assert!(
            registered_client(&serde_json::json!({"client_id":"public"}))
                .unwrap()
                .secret
                .is_none()
        );
        assert_eq!(registered_client(&serde_json::json!({"client_id":"private","client_secret":"secret","token_endpoint_auth_method":"client_secret_post"})).unwrap().secret.map(String::from).as_deref(), Some("secret"));
    }

    fn gmail_upstream() -> crate::gateway::Upstream {
        serde_json::from_value(serde_json::json!({"prefix":"gmail","url":"https://gmailmcp.googleapis.com/mcp/v1","auth":"oauth","client_id":"id","authorization_endpoint":"https://accounts.google.com/o/oauth2/v2/auth","token_endpoint":"https://oauth2.googleapis.com/token","auth_params":{"access_type":"offline","prompt":"consent"}})).unwrap()
    }

    #[test]
    fn static_endpoints_build_authorize_url_with_auth_params_and_no_resource() {
        let upstream = gmail_upstream();
        let server = ServerMetadata::fixed(&upstream).unwrap();
        assert_eq!(server.token_endpoint, "https://oauth2.googleapis.com/token");
        let url = server
            .authorization_url(
                "id",
                "http://127.0.0.1:1/callback",
                "state",
                &verifier(&[1; 32]),
                resource_indicator(&upstream, "https://gmailmcp.googleapis.com/mcp/v1"),
                &["https://www.googleapis.com/auth/gmail.readonly".into()],
                &upstream.auth_params,
            )
            .unwrap();
        assert!(url
            .as_str()
            .starts_with("https://accounts.google.com/o/oauth2/v2/auth?"));
        let params: std::collections::BTreeMap<_, _> = url.query_pairs().into_owned().collect();
        assert_eq!(params["access_type"], "offline");
        assert_eq!(params["prompt"], "consent");
        assert_eq!(params["response_type"], "code");
        assert_eq!(params["code_challenge_method"], "S256");
        assert_eq!(
            params["scope"],
            "https://www.googleapis.com/auth/gmail.readonly"
        );
        assert!(!params.contains_key("resource"));
    }

    #[test]
    fn discovery_upstreams_keep_resource_and_have_no_fixed_endpoints() {
        let mut upstream = gmail_upstream();
        upstream.authorization_endpoint = None;
        upstream.token_endpoint = None;
        upstream.auth_params.clear();
        assert!(ServerMetadata::fixed(&upstream).is_none());
        assert_eq!(
            resource_indicator(&upstream, "https://example.com/mcp"),
            Some("https://example.com/mcp")
        );
    }

    #[test]
    fn pkce_and_callback_are_strict() {
        assert_eq!(
            challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        assert_eq!(
            callback("/callback?state=ok&code=abc", "ok", "/callback").as_deref(),
            Some("abc")
        );
        assert!(callback("/callback-wrong?state=ok&code=abc", "ok", "/callback").is_none());
        assert!(callback("/x/../callback?state=ok&code=abc", "ok", "/callback").is_none());
        assert!(callback("/callback?state=no&code=abc", "ok", "/callback").is_none());
        assert!(callback("/callback?state=ok&state=ok&code=abc", "ok", "/callback").is_none());
    }

    #[test]
    fn tokens_feed_http_redaction() {
        let tokens = tokens();
        assert!(tokens.expired(42));
        assert!(!tokens.expired(41));
        let result = crate::gateway::http_result(
            serde_json::json!({"jsonrpc":"2.0","id":1,"result":{"value":"Bearer access-secret-value refresh-secret-value tiny"}}),
            1,
            &tokens.secrets(),
        ).unwrap().to_string();
        assert!(!result.contains("access-secret-value"));
        assert!(!result.contains("refresh-secret-value"));
        assert!(!result.contains("tiny"));
    }

    #[test]
    fn url_and_challenge_reject_unsafe_values() {
        assert!(safe_url("http://example.com/path").is_none());
        assert!(safe_url("https://user@example.com/path").is_none());
        assert!(safe_url("http://127.0.0.1:123/a").is_some());
        assert_eq!(
            metadata_challenge("Bearer resource_metadata=\"https://example.com/meta\""),
            Some("https://example.com/meta".into())
        );
    }

    #[test]
    fn slack_top_level_user_token_and_ok_false() {
        let tokens = tokens();
        let updated = tokens.updated(&serde_json::json!({"ok":true,"access_token":"user-token","token_type":"user","authed_user":{"id":"U12345","scope":"read,write"}}), 50);
        assert!(updated.is_ok(), "documented user token must be accepted");
        assert_eq!(updated.unwrap().access_token, "user-token");
    }

    #[test]
    fn slack_ok_false_rejects_token_shaped_response() {
        assert!(tokens().updated(&serde_json::json!({"ok":false,"error":"invalid_code","access_token":"bad","token_type":"Bearer"}), 50).is_err(), "ok:false must reject even a token-shaped response");
    }

    #[test]
    fn confidential_auth_prefers_post_and_supports_basic_only_metadata() {
        for (methods, expected) in [
            (
                serde_json::json!(["client_secret_post", "client_secret_basic"]),
                Some(ClientAuth::Post),
            ),
            (
                serde_json::json!(["client_secret_basic"]),
                Some(ClientAuth::Basic),
            ),
            (serde_json::json!(["none"]), None),
            (serde_json::json!([]), None),
        ] {
            let metadata = serde_json::json!({"issuer":"https://example.com", "authorization_endpoint":"https://example.com/auth", "token_endpoint":"https://example.com/token", "token_endpoint_auth_methods_supported":methods});
            let server = ServerMetadata::parse(&metadata, "https://example.com").unwrap();
            assert_eq!(server.client_auth(true).ok(), expected);
            assert_eq!(server.client_auth(false).unwrap(), ClientAuth::Post);
        }
        assert_eq!(
            basic_authorization("id: +", "secret/~*"),
            format!("Basic {}", STANDARD.encode("id%3A+%2B:secret%2F%7E*"))
        );
    }

    const DOCUMENT: &str = "https://client.example/oauth/client.json";

    fn oauth_upstream(extra: Value) -> crate::gateway::Upstream {
        let mut upstream =
            serde_json::json!({"prefix":"remote","url":"https://example.com/mcp","auth":"oauth"});
        for (key, value) in extra.as_object().unwrap() {
            upstream[key] = value.clone();
        }
        serde_json::from_value(upstream).unwrap()
    }

    fn server(extra: Value) -> ServerMetadata {
        let mut metadata = serde_json::json!({"issuer":"https://example.com","authorization_endpoint":"https://example.com/authorize","token_endpoint":"https://example.com/token"});
        for (key, value) in extra.as_object().unwrap() {
            metadata[key] = value.clone();
        }
        ServerMetadata::parse(&metadata, "https://example.com").unwrap()
    }

    fn both_routes() -> ServerMetadata {
        server(
            serde_json::json!({"registration_endpoint":"https://example.com/register","client_id_metadata_document_supported":true}),
        )
    }

    fn document_url() -> MetadataDocumentUrl {
        MetadataDocumentUrl::parse(DOCUMENT).unwrap()
    }

    fn redirect(port: u16) -> RedirectUri {
        redirect_uri(&oauth_upstream(serde_json::json!({})), port).unwrap()
    }

    #[test]
    fn client_strategy_prefers_a_configured_client_id() {
        let upstream = oauth_upstream(serde_json::json!({"client_id":"configured"}));
        let Ok(ClientStrategy::Configured(id)) = client_strategy(&upstream, &both_routes()) else {
            panic!("expected the configured client");
        };
        assert_eq!(String::from(id), "configured");
    }

    #[test]
    fn client_strategy_registers_when_both_routes_are_advertised() {
        let Ok(ClientStrategy::Dynamic(endpoint)) =
            client_strategy(&oauth_upstream(serde_json::json!({})), &both_routes())
        else {
            panic!("expected dynamic registration");
        };
        assert_eq!(endpoint.as_url().as_str(), "https://example.com/register");
    }

    #[test]
    fn client_strategy_falls_back_to_the_metadata_document() {
        let metadata = server(serde_json::json!({"client_id_metadata_document_supported":true}));
        for (extra, expected) in [
            (serde_json::json!({}), DEFAULT_CLIENT_METADATA_URL),
            (
                serde_json::json!({"client_metadata_url":DOCUMENT}),
                DOCUMENT,
            ),
        ] {
            assert_eq!(
                client_strategy(&oauth_upstream(extra), &metadata),
                Ok(ClientStrategy::MetadataDocument(
                    MetadataDocumentUrl::parse(expected).unwrap()
                ))
            );
        }
        let invalid = oauth_upstream(serde_json::json!({"client_metadata_url":"nonsense"}));
        assert_eq!(
            client_strategy(&invalid, &metadata),
            Err(ClientStrategyError::NoClientRoute)
        );
    }

    #[test]
    fn client_strategy_fails_without_any_route() {
        let upstream = oauth_upstream(serde_json::json!({}));
        for extra in [
            serde_json::json!({}),
            serde_json::json!({"client_id_metadata_document_supported":false}),
            serde_json::json!({"client_id_metadata_document_supported":"true"}),
        ] {
            assert_eq!(
                client_strategy(&upstream, &server(extra)),
                Err(ClientStrategyError::NoClientRoute)
            );
        }
        let fixed = ServerMetadata::fixed(&gmail_upstream()).unwrap();
        assert_eq!(
            client_strategy(&upstream, &fixed),
            Err(ClientStrategyError::NoClientRoute)
        );
        let message = ClientStrategyError::NoClientRoute.to_string();
        for option in [
            "client_id",
            "dynamic client registration",
            "client ID metadata documents",
        ] {
            assert!(message.contains(option), "{message}");
        }
    }

    #[test]
    fn callback_port_is_fixed_only_when_configured_or_listed_by_the_document() {
        let document = ClientStrategy::MetadataDocument(document_url());
        let dynamic =
            client_strategy(&oauth_upstream(serde_json::json!({})), &both_routes()).unwrap();
        let configured = client_strategy(
            &oauth_upstream(serde_json::json!({"client_id":"id"})),
            &both_routes(),
        )
        .unwrap();
        let unset = oauth_upstream(serde_json::json!({}));
        let set = oauth_upstream(serde_json::json!({"redirect_port":8765}));
        for strategy in [&dynamic, &configured] {
            assert_eq!(callback_port(&unset, strategy), CallbackPort::Ephemeral);
        }
        assert_eq!(
            callback_port(&unset, &document),
            CallbackPort::Fixed(METADATA_REDIRECT_PORT)
        );
        for strategy in [&dynamic, &configured, &document] {
            assert_eq!(callback_port(&set, strategy), CallbackPort::Fixed(8765));
        }
        assert_eq!(METADATA_REDIRECT_PORT, 33418);
    }

    #[test]
    fn redirect_uri_rejects_unsafe_text() {
        let upstream = oauth_upstream(
            serde_json::json!({"redirect_port":1,"redirect_uri":"http://example.com/return"}),
        );
        assert_eq!(redirect_uri(&upstream, 1), Err(RedirectUriError::Invalid));
        assert!(RedirectUriError::Invalid
            .to_string()
            .contains("redirect_uri"));
    }

    #[test]
    fn metadata_document_urls_need_https_and_a_path() {
        for (text, expected) in [
            ("nonsense", MetadataUrlError::Invalid),
            ("https://user@client.example/a", MetadataUrlError::Invalid),
            ("https://:pass@client.example/a", MetadataUrlError::Invalid),
            ("https://client.example/a#b", MetadataUrlError::Invalid),
            ("http://client.example/a", MetadataUrlError::NotHttps),
            ("http://127.0.0.1/a", MetadataUrlError::NotHttps),
            ("https://client.example", MetadataUrlError::RootPath),
            ("https://client.example/", MetadataUrlError::RootPath),
            ("https://client.example/a/..", MetadataUrlError::RootPath),
        ] {
            assert_eq!(MetadataDocumentUrl::parse(text), Err(expected), "{text}");
        }
        let url = document_url();
        assert_eq!(url.to_string(), DOCUMENT);
        assert_eq!(String::from(url.client_id()), DOCUMENT);
        assert!(MetadataDocumentUrl::parse(DEFAULT_CLIENT_METADATA_URL).is_ok());
    }

    #[test]
    fn client_metadata_url_setting_is_typed_and_mapped_at_validation() {
        assert_eq!(
            client_metadata_url(&oauth_upstream(serde_json::json!({}))),
            Ok(None)
        );
        assert_eq!(
            client_metadata_url(&oauth_upstream(
                serde_json::json!({"client_metadata_url":DOCUMENT})
            )),
            Ok(Some(document_url()))
        );
        for (extra, expected) in [
            (
                serde_json::json!({"client_metadata_url":"nonsense"}),
                MetadataUrlError::Invalid,
            ),
            (
                serde_json::json!({"client_metadata_url":"http://client.example/a"}),
                MetadataUrlError::NotHttps,
            ),
            (
                serde_json::json!({"client_metadata_url":"https://client.example"}),
                MetadataUrlError::RootPath,
            ),
            (
                serde_json::json!({"client_metadata_url":DOCUMENT,"auth":null}),
                MetadataUrlError::RequiresOAuth,
            ),
            (
                serde_json::json!({"client_metadata_url":DOCUMENT,"client_id":"id"}),
                MetadataUrlError::ConflictsWithClientId,
            ),
        ] {
            let upstream = oauth_upstream(extra);
            assert_eq!(client_metadata_url(&upstream), Err(expected));
            let message = expected.to_string();
            assert!(message.contains("client_metadata_url"), "{message}");
            assert_eq!(validate_settings(&upstream), Err(message.as_str()));
        }
    }

    #[test]
    fn metadata_document_must_name_its_own_url_and_list_the_redirect() {
        let url = document_url();
        let value = serde_json::json!({"client_id":DOCUMENT,"redirect_uris":["http://127.0.0.1:33418/callback", 7, "custom:/callback"]});
        let document = ClientMetadataDocument::parse(&value, &url).unwrap();
        assert_eq!(document.client_id, url);
        assert_eq!(document.redirect_uris, vec![redirect(33418)]);
        assert_eq!(document.allows(&redirect(33418)), Ok(()));
        let unlisted = document.allows(&redirect(1234));
        assert_eq!(
            unlisted,
            Err(MetadataDocumentError::RedirectNotListed {
                redirect: redirect(1234),
                listed: vec![redirect(33418)],
            })
        );
        let message = unlisted.unwrap_err().to_string();
        assert!(
            message.contains("http://127.0.0.1:1234/callback")
                && message.contains("http://127.0.0.1:33418/callback")
                && message.contains("redirect_port"),
            "{message}"
        );
        let empty = ClientMetadataDocument::parse(&serde_json::json!({"client_id":DOCUMENT}), &url)
            .unwrap();
        assert!(empty.allows(&redirect(33418)).is_err());
    }

    #[test]
    fn metadata_document_rejects_bad_shapes_and_mismatched_ids() {
        let url = document_url();
        for (value, expected) in [
            (serde_json::json!([]), MetadataDocumentError::NotJson),
            (serde_json::json!("text"), MetadataDocumentError::NotJson),
            (
                serde_json::json!({}),
                MetadataDocumentError::MissingClientId,
            ),
            (
                serde_json::json!({"client_id":7}),
                MetadataDocumentError::MissingClientId,
            ),
            (
                serde_json::json!({"client_id":""}),
                MetadataDocumentError::MissingClientId,
            ),
            (
                serde_json::json!({"client_id":"https://client.example/oauth/client.json/"}),
                MetadataDocumentError::ClientIdMismatch {
                    expected: url.clone(),
                    found: "https://client.example/oauth/client.json/".into(),
                },
            ),
        ] {
            assert_eq!(
                ClientMetadataDocument::parse(&value, &url).err(),
                Some(expected),
                "{value}"
            );
        }
        let message = MetadataDocumentError::ClientIdMismatch {
            expected: url,
            found: "\u{1b}[31m".into(),
        }
        .to_string();
        assert!(!message.contains('\u{1b}'), "{message}");
        assert!(message.contains(DOCUMENT), "{message}");
    }

    #[test]
    fn default_client_metadata_url_is_the_project_site() {
        assert_eq!(
            DEFAULT_CLIENT_METADATA_URL,
            "https://mcptools.cloudbridge.uy/oauth/client-metadata.json"
        );
    }

    #[test]
    fn repository_metadata_document_matches_the_constants() {
        let value: Value =
            serde_json::from_str(include_str!("../../../site/oauth/client-metadata.json")).unwrap();
        let url = MetadataDocumentUrl::parse(DEFAULT_CLIENT_METADATA_URL).unwrap();
        let document = ClientMetadataDocument::parse(&value, &url).unwrap();
        assert_eq!(document.allows(&redirect(METADATA_REDIRECT_PORT)), Ok(()));
        let listed: Vec<_> = document
            .redirect_uris
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(
            listed,
            [
                format!("http://127.0.0.1:{METADATA_REDIRECT_PORT}/callback"),
                format!("http://localhost:{METADATA_REDIRECT_PORT}/callback"),
            ]
        );
        assert_eq!(value["client_id"], DEFAULT_CLIENT_METADATA_URL);
        assert_eq!(value["client_name"], "mcptools");
        assert_eq!(
            value["grant_types"],
            serde_json::json!(["authorization_code", "refresh_token"])
        );
        assert_eq!(value["response_types"], serde_json::json!(["code"]));
        assert_eq!(value["token_endpoint_auth_method"], "none");
    }

    #[test]
    fn registration_errors_are_typed_and_secrets_stay_out_of_debug() {
        for (value, expected) in [
            (serde_json::json!({}), RegistrationError::MissingClientId),
            (
                serde_json::json!({"client_id":"id","token_endpoint_auth_method":"client_secret_post"}),
                RegistrationError::MissingClientSecret,
            ),
            (
                serde_json::json!({"client_id":"id","token_endpoint_auth_method":"private_key_jwt"}),
                RegistrationError::UnsupportedAuthMethod,
            ),
        ] {
            assert_eq!(registered_client(&value).err(), Some(expected));
            assert!(expected.to_string().contains("client_id"));
        }
        let identity = registered_client(&serde_json::json!({"client_id":"id","client_secret":"hidden-secret","token_endpoint_auth_method":"client_secret_post"})).unwrap();
        assert!(!format!("{identity:?}").contains("hidden-secret"));
    }

    #[test]
    fn proxy_redirect_path_preserves_state_and_path_checks() {
        assert_eq!(
            callback("/slack/return?state=ok&code=abc", "ok", "/slack/return").as_deref(),
            Some("abc")
        );
        for target in [
            "/callback?state=ok&code=abc",
            "/slack/return?state=wrong&code=abc",
            "/slack/return?state=ok&code=abc&code=other",
            "/slack/x/../return?state=ok&code=abc",
        ] {
            assert!(callback(target, "ok", "/slack/return").is_none());
        }
    }
}
