use crate::prelude::*;
use mcptools_core::gateway::{self, HttpResponseType, Incompatible, Upstream};
use mcptools_core::gateway_status;
use mcptools_core::oauth::{self, RefreshAction};
use mcptools_core::sse::{self, ResumeDecision, StreamState};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

#[derive(Debug)]
pub struct Rejected {
    prefix: String,
    pub status: u16,
    pub reason: String,
}

impl std::fmt::Display for Rejected {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "Upstream {} HTTP {}", self.prefix, self.status)
    }
}

impl std::error::Error for Rejected {}

const REJECTION_BODY_LIMIT: usize = 8192;
const RESPONSE_LIMIT: usize = 4 * 1024 * 1024;

pub struct Client {
    http: reqwest::Client,
    url: String,
    prefix: String,
    headers: reqwest::header::HeaderMap,
    session: Option<String>,
    protocol: Option<String>,
    next_id: u64,
    secrets: Vec<String>,
    upstream: Upstream,
    tokens: Option<mcptools_core::oauth::Tokens>,
}

impl Client {
    pub async fn start(upstream: &Upstream) -> Result<Self> {
        let mut environment = std::collections::BTreeMap::new();
        for value in upstream.headers.values() {
            let template = gateway::EnvTemplate::parse(value).map_err(|reason| eyre!(reason))?;
            for name in template.variables() {
                if let Ok(value) = std::env::var(name) {
                    environment.insert(name.to_owned(), value);
                }
            }
        }
        let resolved = gateway::resolve_http_headers(upstream, &environment)?;
        let mut secrets = gateway::http_secrets(&resolved);
        secrets.extend(environment.into_values().filter(|value| !value.is_empty()));
        let mut headers = reqwest::header::HeaderMap::new();
        for (name, value) in &resolved {
            let name = reqwest::header::HeaderName::from_bytes(name.as_bytes())
                .map_err(|_| eyre!("Invalid upstream headers"))?;
            let mut value = reqwest::header::HeaderValue::from_str(value)
                .map_err(|_| eyre!("Invalid upstream headers"))?;
            value.set_sensitive(true);
            headers.insert(name, value);
        }
        headers.insert(
            reqwest::header::ACCEPT,
            reqwest::header::HeaderValue::from_static("application/json, text/event-stream"),
        );
        headers.insert(
            reqwest::header::CONTENT_TYPE,
            reqwest::header::HeaderValue::from_static("application/json"),
        );
        headers.remove("Mcp-Session-Id");
        headers.remove("MCP-Protocol-Version");
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| eyre!("Cannot create upstream client"))?;
        let mut client = Self {
            http,
            url: upstream
                .url
                .clone()
                .ok_or_else(|| eyre!("Missing upstream URL"))?,
            prefix: upstream.prefix.clone(),
            headers,
            session: None,
            protocol: None,
            next_id: 0,
            secrets,
            upstream: upstream.clone(),
            tokens: if upstream.auth.as_deref() == Some("oauth") {
                Some(super::oauth::load(upstream)?)
            } else {
                None
            },
        };
        if let Some(tokens) = &client.tokens {
            client.secrets.extend(tokens.secrets());
            if let Some(secret) = super::oauth::resolve_client_secret(upstream)? {
                client.secrets.push(secret.clone());
                let authorization = oauth::basic_authorization(&tokens.client_id, &secret);
                client
                    .secrets
                    .extend(gateway::http_secrets(&std::collections::BTreeMap::from([
                        ("Authorization".into(), authorization),
                    ])));
            }
            client.secrets.sort();
            client.secrets.dedup();
        }
        let started = async {
            let result = client
                .request(
                    "initialize",
                    gateway::initialize_params(env!("MCPTOOLS_VERSION")),
                    super::startup_timeout(),
                )
                .await?;
            let version =
                gateway::negotiate_initialize(&result).map_err(
                    |incompatible| match incompatible {
                        Incompatible::Protocol => {
                            eyre!("Upstream {} incompatible protocol", client.prefix)
                        }
                        Incompatible::Tools => {
                            eyre!("Upstream {} incompatible tools", client.prefix)
                        }
                    },
                )?;
            client.protocol = Some(version.to_owned());
            client
                .post(
                    json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
                    None,
                    super::startup_timeout(),
                )
                .await?;
            Ok(())
        }
        .await;
        if let Err(error) = started {
            client.stop().await;
            return Err(error);
        }
        Ok(client)
    }

    pub async fn request(
        &mut self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value> {
        self.next_id += 1;
        let id = self.next_id;
        self.post(
            json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}),
            Some(id),
            timeout,
        )
        .await?
        .ok_or_else(|| eyre!("Upstream {} missing response", self.prefix))
    }

    async fn post(
        &mut self,
        message: Value,
        id: Option<u64>,
        timeout: Duration,
    ) -> Result<Option<Value>> {
        let mut refreshed = false;
        match oauth::refresh_action(self.tokens.as_ref(), super::oauth::now(), None, false) {
            RefreshAction::Refresh => {
                self.refresh().await?;
                refreshed = true;
            }
            RefreshAction::Login => return Err(super::oauth::login_error(&self.upstream)),
            RefreshAction::Send => {}
        }
        let mut response = self.send(&message, timeout).await?;
        match oauth::refresh_action(
            self.tokens.as_ref(),
            super::oauth::now(),
            Some(response.status().as_u16()),
            refreshed,
        ) {
            RefreshAction::Refresh => {
                self.refresh().await?;
                response = self.send(&message, timeout).await?;
                if oauth::refresh_action(
                    self.tokens.as_ref(),
                    super::oauth::now(),
                    Some(response.status().as_u16()),
                    true,
                ) == RefreshAction::Login
                {
                    return Err(super::oauth::login_error(&self.upstream));
                }
            }
            RefreshAction::Login => return Err(super::oauth::login_error(&self.upstream)),
            RefreshAction::Send => {}
        }
        let status = response.status();
        if !status.is_success() {
            let mut body = Vec::new();
            while body.len() < REJECTION_BODY_LIMIT {
                match response.chunk().await {
                    Ok(Some(chunk)) => body.extend_from_slice(&chunk),
                    _ => break,
                }
            }
            body.truncate(REJECTION_BODY_LIMIT);
            return Err(color_eyre::eyre::Report::new(Rejected {
                prefix: self.prefix.clone(),
                status: status.as_u16(),
                reason: gateway_status::safe_reason(
                    status.as_u16(),
                    &String::from_utf8_lossy(&body),
                    &self.secrets,
                ),
            }));
        }
        if let Some(session) = gateway::http_session_header(
            message["method"].as_str().unwrap_or_default(),
            response
                .headers()
                .get("Mcp-Session-Id")
                .and_then(|value| value.to_str().ok()),
        ) {
            self.session = Some(session.to_owned());
        }
        let Some(id) = id else { return Ok(None) };
        let kind = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .and_then(gateway::http_response_type)
            .ok_or_else(|| eyre!("Upstream {} invalid response type", self.prefix))?;
        if kind == HttpResponseType::EventStream {
            return self.follow_stream(response, id, timeout).await.map(Some);
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|error| {
            if error.is_timeout() {
                eyre!("Upstream {} timed out", self.prefix)
            } else {
                eyre!("Upstream {} response failed", self.prefix)
            }
        })? {
            bytes.extend_from_slice(&chunk);
            if bytes.len() > RESPONSE_LIMIT {
                return Err(eyre!("Upstream {} response too large", self.prefix));
            }
        }
        let value = serde_json::from_slice(&bytes)
            .map_err(|_| eyre!("Upstream {} invalid JSON", self.prefix))?;
        self.result(value, id).map(Some)
    }

    async fn follow_stream(
        &mut self,
        mut response: reqwest::Response,
        id: u64,
        timeout: Duration,
    ) -> Result<Value> {
        let deadline = Instant::now() + timeout;
        let mut state = StreamState::default();
        loop {
            if let Some(value) = self.drain_stream(&mut response, id, &mut state).await? {
                return self.result(value, id);
            }
            let (last_event_id, delay) = match state.decide() {
                ResumeDecision::Resume {
                    last_event_id,
                    delay,
                } => (last_event_id, delay),
                ResumeDecision::NoEventId | ResumeDecision::Exhausted => {
                    return Err(self.dropped());
                }
            };
            tokio::time::sleep(delay.min(deadline.saturating_duration_since(Instant::now()))).await;
            response = self.resume(&last_event_id, deadline).await?;
        }
    }

    async fn drain_stream(
        &self,
        response: &mut reqwest::Response,
        id: u64,
        state: &mut StreamState,
    ) -> Result<Option<Value>> {
        let mut bytes = Vec::new();
        loop {
            match response.chunk().await {
                Ok(Some(chunk)) => bytes.extend_from_slice(&chunk),
                Ok(None) => return Ok(None),
                Err(error) if error.is_timeout() => return Err(self.timed_out()),
                Err(_) => return Ok(None),
            }
            if bytes.len() > RESPONSE_LIMIT {
                return Err(eyre!("Upstream {} response too large", self.prefix));
            }
            while let Some((end, event)) = sse::next_event(&bytes) {
                bytes.drain(..end);
                state.observe(&event);
                if let Ok(value) = serde_json::from_str::<Value>(&event.data) {
                    if value.get("id") == Some(&json!(id)) {
                        return Ok(Some(value));
                    }
                }
            }
        }
    }

    async fn resume(
        &mut self,
        last_event_id: &str,
        deadline: Instant,
    ) -> Result<reqwest::Response> {
        let mut refreshed = false;
        match oauth::refresh_action(self.tokens.as_ref(), super::oauth::now(), None, false) {
            RefreshAction::Refresh => {
                self.refresh_before(deadline).await?;
                refreshed = true;
            }
            RefreshAction::Login => return Err(super::oauth::login_error(&self.upstream)),
            RefreshAction::Send => {}
        }
        let mut response = self.send_resume(last_event_id, deadline).await?;
        match oauth::refresh_action(
            self.tokens.as_ref(),
            super::oauth::now(),
            Some(response.status().as_u16()),
            refreshed,
        ) {
            RefreshAction::Refresh => {
                self.refresh_before(deadline).await?;
                response = self.send_resume(last_event_id, deadline).await?;
                if oauth::refresh_action(
                    self.tokens.as_ref(),
                    super::oauth::now(),
                    Some(response.status().as_u16()),
                    true,
                ) == RefreshAction::Login
                {
                    return Err(super::oauth::login_error(&self.upstream));
                }
            }
            RefreshAction::Login => return Err(super::oauth::login_error(&self.upstream)),
            RefreshAction::Send => {}
        }
        let is_stream = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .and_then(gateway::http_response_type)
            == Some(HttpResponseType::EventStream);
        if !response.status().is_success() || !is_stream {
            return Err(self.dropped());
        }
        Ok(response)
    }

    async fn refresh_before(&mut self, deadline: Instant) -> Result<()> {
        let remaining = deadline.saturating_duration_since(Instant::now());
        tokio::time::timeout(remaining, self.refresh())
            .await
            .map_err(|_| self.timed_out())?
    }

    async fn send_resume(
        &self,
        last_event_id: &str,
        deadline: Instant,
    ) -> Result<reqwest::Response> {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(self.timed_out());
        }
        let mut headers = self.headers.clone();
        headers.remove(reqwest::header::CONTENT_TYPE);
        headers.insert(
            reqwest::header::ACCEPT,
            reqwest::header::HeaderValue::from_static("text/event-stream"),
        );
        let mut request = self
            .http
            .get(&self.url)
            .headers(headers)
            .timeout(remaining)
            .header("Last-Event-ID", last_event_id);
        if let Some(tokens) = &self.tokens {
            request = request.bearer_auth(&tokens.access_token);
        }
        if let Some(session) = &self.session {
            request = request.header("Mcp-Session-Id", session);
        }
        if let Some(protocol) = &self.protocol {
            request = request.header("MCP-Protocol-Version", protocol);
        }
        request.send().await.map_err(|error| {
            if error.is_timeout() {
                self.timed_out()
            } else {
                self.dropped()
            }
        })
    }

    fn dropped(&self) -> color_eyre::eyre::Report {
        eyre!(
            "Upstream {} stream dropped and could not be resumed",
            self.prefix
        )
    }

    fn timed_out(&self) -> color_eyre::eyre::Report {
        eyre!("Upstream {} timed out", self.prefix)
    }

    async fn refresh(&mut self) -> Result<()> {
        let tokens = self
            .tokens
            .as_mut()
            .ok_or_else(|| super::oauth::login_error(&self.upstream))?;
        self.secrets.extend(tokens.secrets());
        let result = super::oauth::refresh(&self.upstream, tokens).await;
        self.secrets.extend(tokens.secrets());
        self.secrets.sort();
        self.secrets.dedup();
        result
    }

    async fn send(&self, message: &Value, timeout: Duration) -> Result<reqwest::Response> {
        let mut request = self
            .http
            .post(&self.url)
            .headers(self.headers.clone())
            .timeout(timeout)
            .json(message);
        if let Some(tokens) = &self.tokens {
            request = request.bearer_auth(&tokens.access_token);
        }
        if let Some(session) = &self.session {
            request = request.header("Mcp-Session-Id", session);
        }
        if let Some(protocol) = &self.protocol {
            request = request.header("MCP-Protocol-Version", protocol);
        }
        request.send().await.map_err(|error| {
            if error.is_timeout() {
                eyre!("Upstream {} timed out", self.prefix)
            } else {
                eyre!("Upstream {} request failed", self.prefix)
            }
        })
    }

    fn result(&self, value: Value, id: u64) -> Result<Value> {
        gateway::http_result(value, id, &self.secrets)
            .map_err(|error| eyre!("Upstream {} {error}", self.prefix))
    }

    pub async fn stop(self) {
        if let Some(session) = self.session {
            let mut request = self
                .http
                .delete(&self.url)
                .headers(self.headers)
                .header("Mcp-Session-Id", session)
                .timeout(Duration::from_secs(3));
            if let Some(tokens) = self.tokens {
                request = request.bearer_auth(tokens.access_token);
            }
            if let Some(protocol) = self.protocol {
                request = request.header("MCP-Protocol-Version", protocol);
            }
            let _ = request.send().await;
        }
    }
}
