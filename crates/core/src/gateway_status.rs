use crate::gateway::Upstream;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Transport {
    Stdio,
    Http,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AuthKind {
    Oauth,
    Header,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Credential {
    Missing,
    Valid {
        expires_at: Option<u64>,
        refreshable: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Probe {
    Initialized,
    Unreachable,
    LoginRequired,
    Rejected {
        status: Option<u16>,
        message: Option<String>,
    },
    Incompatible,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    Ok,
    Expired,
    Refreshable,
    NotLoggedIn,
    Failed(String),
    Unreachable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Row {
    pub name: String,
    pub transport: Transport,
    pub auth: AuthKind,
    pub state: String,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoginAction {
    Login,
    SkipOk,
    NotRenewable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoginResult {
    LoggedIn,
    Failed(String),
    SkippedOk,
    NotRenewable,
}

const REASON_LIMIT: usize = 200;

pub fn transport(upstream: &Upstream) -> Transport {
    if upstream.url.is_some() {
        Transport::Http
    } else {
        Transport::Stdio
    }
}

pub fn auth_kind(upstream: &Upstream) -> AuthKind {
    if upstream.auth.as_deref() == Some("oauth") {
        AuthKind::Oauth
    } else if upstream.headers.is_empty() {
        AuthKind::None
    } else {
        AuthKind::Header
    }
}

fn expired(credential: Credential, now: u64) -> bool {
    matches!(credential, Credential::Valid { expires_at: Some(at), .. } if at <= now)
}

fn refreshable(credential: Credential) -> bool {
    matches!(
        credential,
        Credential::Valid {
            refreshable: true,
            ..
        }
    )
}

pub fn offline_state(auth: AuthKind, credential: Credential, now: u64) -> State {
    if auth != AuthKind::Oauth {
        return State::Ok;
    }
    match credential {
        Credential::Missing => State::NotLoggedIn,
        _ if !expired(credential, now) => State::Ok,
        _ if refreshable(credential) => State::Refreshable,
        _ => State::Expired,
    }
}

pub fn needs_probe(auth: AuthKind, credential: Credential, now: u64) -> bool {
    auth != AuthKind::Oauth
        || matches!(
            offline_state(auth, credential, now),
            State::Ok | State::Refreshable
        )
}

pub fn live_state(auth: AuthKind, credential: Credential, probe: Probe, now: u64) -> State {
    if auth == AuthKind::Oauth && !needs_probe(auth, credential, now) {
        return offline_state(auth, credential, now);
    }
    match probe {
        Probe::Initialized => State::Ok,
        Probe::Unreachable => State::Unreachable,
        Probe::LoginRequired if credential == Credential::Missing => State::NotLoggedIn,
        Probe::LoginRequired => State::Expired,
        Probe::Incompatible => State::Failed("incompatible MCP protocol".to_owned()),
        Probe::Rejected { status, message } => {
            let head = status.map_or_else(|| "rejected".to_owned(), |code| format!("HTTP {code}"));
            State::Failed(match message.filter(|text| !text.is_empty()) {
                Some(text) => format!("{head}: {text}"),
                None => head,
            })
        }
    }
}

pub fn safe_reason(_status: u16, body: &str, secrets: &[String]) -> String {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(body) else {
        return String::new();
    };
    let text = [
        &value["error"]["message"],
        &value["message"],
        &value["error"],
        &value["error_description"],
    ]
    .into_iter()
    .find_map(|candidate| candidate.as_str())
    .unwrap_or_default();
    let mut text = text.to_owned();
    for secret in secrets.iter().filter(|secret| !secret.is_empty()) {
        text = text.replace(secret.as_str(), "[redacted]");
    }
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(REASON_LIMIT)
        .collect::<String>()
        .trim()
        .to_owned()
}

impl State {
    fn label(&self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Expired => "expired",
            Self::Refreshable => "refreshable",
            Self::NotLoggedIn => "not_logged_in",
            Self::Failed(_) => "failed",
            Self::Unreachable => "unreachable",
        }
    }
}

pub fn row(upstream: &Upstream, state: State) -> Row {
    Row {
        name: upstream.prefix.clone(),
        transport: transport(upstream),
        auth: auth_kind(upstream),
        state: state.label().to_owned(),
        reason: match state {
            State::Failed(reason) => Some(reason),
            _ => None,
        },
    }
}

pub fn login_hint(name: &str) -> String {
    format!(
        "call gateway_status, then gateway_login {{\"name\":\"{name}\"}} with allowWrites; the user approves in the browser; no restart needed. Fallback: run mcptools gateway login {name}"
    )
}

pub fn login_required_message(name: &str) -> String {
    format!(
        "OAuth authentication failed for {name}; {}",
        login_hint(name)
    )
}

pub fn auth_notices(rows: &[Row], with_tools: &[String]) -> Vec<String> {
    rows.iter()
        .filter(|row| row.auth == AuthKind::Oauth)
        .filter(|row| {
            !matches!(row.state.as_str(), "ok" | "refreshable") || !with_tools.contains(&row.name)
        })
        .map(|row| {
            format!(
                "upstream {} is skipped or not logged in ({}); its tools are not absent: {}",
                row.name,
                row.state,
                login_hint(&row.name)
            )
        })
        .collect()
}

pub fn all_ok(rows: &[Row]) -> bool {
    rows.iter().all(|row| row.state == "ok")
}

fn word<T: Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

pub fn render_table(rows: &[Row]) -> String {
    let cells: Vec<[String; 4]> = rows
        .iter()
        .map(|row| {
            let state = match &row.reason {
                Some(reason) if !reason.is_empty() => format!("{}: {reason}", row.state),
                _ => row.state.clone(),
            };
            [
                row.name.clone(),
                word(&row.transport),
                word(&row.auth),
                state,
            ]
        })
        .collect();
    let header = ["NAME", "TRANSPORT", "AUTH", "STATE"].map(str::to_owned);
    let widths: Vec<usize> = (0..3)
        .map(|column| {
            std::iter::once(&header)
                .chain(&cells)
                .map(|line| line[column].chars().count())
                .max()
                .unwrap_or(0)
        })
        .collect();
    std::iter::once(&header)
        .chain(&cells)
        .map(|line| {
            format!(
                "{:<w0$}  {:<w1$}  {:<w2$}  {}",
                line[0],
                line[1],
                line[2],
                line[3],
                w0 = widths[0],
                w1 = widths[1],
                w2 = widths[2]
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn render_json(rows: &[Row]) -> String {
    serde_json::to_string_pretty(rows).unwrap_or_else(|_| "[]".to_owned())
}

pub fn login_plan(rows: &[Row]) -> Vec<(String, LoginAction)> {
    rows.iter()
        .map(|row| {
            let action = match (row.state.as_str(), row.auth) {
                ("ok", _) => LoginAction::SkipOk,
                (_, AuthKind::Oauth) => LoginAction::Login,
                _ => LoginAction::NotRenewable,
            };
            (row.name.clone(), action)
        })
        .collect()
}

pub fn render_login_summary(results: &[(String, LoginResult)]) -> String {
    results
        .iter()
        .map(|(name, result)| match result {
            LoginResult::LoggedIn => format!("{name}: logged in"),
            LoginResult::Failed(reason) => format!("{name}: failed: {reason}"),
            LoginResult::SkippedOk => format!("{name}: skipped (ok)"),
            LoginResult::NotRenewable => format!("{name}: not renewable by login"),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn login_succeeded(results: &[(String, LoginResult)]) -> bool {
    results
        .iter()
        .all(|(_, result)| !matches!(result, LoginResult::Failed(_)))
}

#[cfg(test)]
mod auth_message_tests {
    use super::*;

    fn row(name: &str, auth: AuthKind, state: &str) -> Row {
        Row {
            name: name.to_owned(),
            transport: Transport::Http,
            auth,
            state: state.to_owned(),
            reason: None,
        }
    }

    #[test]
    fn login_required_message_names_mcp_route_before_cli() {
        let message = login_required_message("remote");
        let mcp = message.find("gateway_status").unwrap();
        let login = message.find("gateway_login").unwrap();
        let cli = message.find("mcptools gateway login remote").unwrap();
        assert!(message.starts_with("OAuth authentication failed for remote; "));
        assert!(mcp < login && login < cli);
        assert!(message.contains("allowWrites"));
        assert!(message.contains("browser"));
        assert!(message.contains("no restart"));
    }

    #[test]
    fn login_hint_names_upstream_in_both_routes() {
        let hint = login_hint("broken");
        assert!(hint.contains("gateway_login {\"name\":\"broken\"}"));
        assert!(hint.contains("run mcptools gateway login broken"));
    }

    #[test]
    fn notices_flag_not_logged_in_expired_and_toolless_oauth_upstreams() {
        let rows = [
            row("a", AuthKind::Oauth, "not_logged_in"),
            row("b", AuthKind::Oauth, "expired"),
            row("c", AuthKind::Oauth, "ok"),
            row("d", AuthKind::Oauth, "refreshable"),
            row("e", AuthKind::Header, "ok"),
        ];
        let with_tools = vec!["b".to_owned(), "d".to_owned(), "e".to_owned()];
        let notices = auth_notices(&rows, &with_tools);
        assert_eq!(notices.len(), 3, "{notices:?}");
        for (notice, name) in notices.iter().zip(["a", "b", "c"]) {
            assert!(notice.contains(&format!("upstream {name}")), "{notice}");
            assert!(notice.contains("gateway_login"), "{notice}");
            assert!(notice.contains("not absent"), "{notice}");
        }
    }

    #[test]
    fn notices_empty_when_every_oauth_upstream_is_healthy() {
        let rows = [row("c", AuthKind::Oauth, "ok")];
        assert!(auth_notices(&rows, &["c".to_owned()]).is_empty());
    }
}
