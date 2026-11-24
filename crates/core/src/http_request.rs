use crate::trace::PermissionKind;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct RequestArgs {
    pub method: String,
    pub url: String,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    pub body: Option<String>,
    pub body_path: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct FetchArgs {
    pub method: Option<String>,
    pub url: String,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    pub body: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StatArgs {
    pub path: String,
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct StatOutput {
    pub size: u64,
    pub is_file: bool,
}

#[derive(Deserialize, Serialize, JsonSchema)]
pub struct Response {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub body: String,
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct FetchResponse {
    pub status: u16,
    pub status_text: String,
    pub headers: BTreeMap<String, String>,
    pub body: String,
}

impl FetchResponse {
    pub fn from_response(response: Response) -> Self {
        Self {
            status_text: status_text(response.status).to_string(),
            status: response.status,
            headers: response.headers,
            body: response.body,
        }
    }
}

pub fn redirect_policy() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::none()
}

pub const MAX_REQUEST_BYTES: u64 = 32 * 1024 * 1024;
pub const MAX_REDIRECTS: usize = 10;
pub const HOST_NOT_ALLOWED_ERROR: &str =
    "HTTP host is not allowed by [http].allowed_hosts or MCPTOOLS_HTTP_ALLOWED_HOSTS override";
pub const REDIRECT_HOST_NOT_ALLOWED_ERROR: &str =
    "HTTP redirect host is not allowed by [http].allowed_hosts or MCPTOOLS_HTTP_ALLOWED_HOSTS override";

pub fn is_allowlist_denial(message: &str) -> bool {
    message == HOST_NOT_ALLOWED_ERROR || message == REDIRECT_HOST_NOT_ALLOWED_ERROR
}

pub fn send_error_message(is_timeout: bool) -> &'static str {
    if is_timeout {
        "HTTP request failed or timed out"
    } else {
        "HTTP request failed"
    }
}

pub fn response_error_message(is_timeout: bool) -> &'static str {
    if is_timeout {
        "HTTP response failed or timed out"
    } else {
        "HTTP response failed"
    }
}

pub fn validate_body_size(size: u64) -> Result<(), &'static str> {
    if size > MAX_REQUEST_BYTES {
        Err("HTTP request body exceeds 32 MiB")
    } else {
        Ok(())
    }
}

pub fn selected_response_header(name: &str) -> bool {
    matches!(
        name,
        "content-type" | "content-length" | "location" | "retry-after" | "etag" | "last-modified"
    )
}

pub fn host_allowed(host: &str, allowed: &str) -> bool {
    allowed
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .any(|s| s.eq_ignore_ascii_case(host))
}

pub fn fetch_permission(method: &str) -> PermissionKind {
    let normalized = method.trim();
    if normalized.eq_ignore_ascii_case("GET") || normalized.eq_ignore_ascii_case("HEAD") {
        PermissionKind::Read
    } else {
        PermissionKind::Write
    }
}

pub fn normalize_fetch_args(args: FetchArgs) -> RequestArgs {
    let method = args
        .method
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .unwrap_or("GET")
        .to_ascii_uppercase();
    RequestArgs {
        method,
        url: args.url,
        headers: args.headers,
        body: args.body,
        body_path: None,
    }
}

pub fn status_text(status: u16) -> &'static str {
    reqwest::StatusCode::from_u16(status)
        .ok()
        .and_then(|code| code.canonical_reason())
        .unwrap_or("")
}

pub fn is_redirect_status(status: u16) -> bool {
    matches!(status, 301 | 302 | 303 | 307 | 308)
}

#[derive(Debug, PartialEq, Eq)]
pub struct RedirectTarget {
    pub url: reqwest::Url,
    pub method: reqwest::Method,
    pub drop_body: bool,
    pub cross_origin: bool,
}

pub fn resolve_redirect(
    current_url: &reqwest::Url,
    status: u16,
    location: &str,
    method: &reqwest::Method,
    allowed: &str,
) -> Result<RedirectTarget, &'static str> {
    let url = current_url
        .join(location)
        .map_err(|_| "Invalid HTTP redirect URL")?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err("Invalid HTTP redirect URL");
    }
    let host = url.host_str().ok_or("Invalid HTTP redirect URL")?;
    if !host_allowed(host, allowed) {
        return Err(REDIRECT_HOST_NOT_ALLOWED_ERROR);
    }
    let (next_method, drop_body) =
        if status == 303 || (matches!(status, 301 | 302) && *method == reqwest::Method::POST) {
            (reqwest::Method::GET, true)
        } else {
            (method.clone(), false)
        };
    let cross_origin = current_url.scheme() != url.scheme()
        || !current_url
            .host_str()
            .zip(url.host_str())
            .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b))
        || current_url.port_or_known_default() != url.port_or_known_default();
    Ok(RedirectTarget {
        url,
        method: next_method,
        drop_body,
        cross_origin,
    })
}

pub fn strip_cross_origin_headers(headers: &mut BTreeMap<String, String>) {
    headers.retain(|name, _| {
        !name.eq_ignore_ascii_case("authorization") && !name.eq_ignore_ascii_case("cookie")
    });
}

pub fn validate(
    args: &RequestArgs,
    allowed: &str,
) -> Result<(reqwest::Method, reqwest::Url), &'static str> {
    let method = args
        .method
        .parse::<reqwest::Method>()
        .map_err(|_| "Invalid HTTP method")?;
    if !matches!(
        method,
        reqwest::Method::GET
            | reqwest::Method::POST
            | reqwest::Method::PUT
            | reqwest::Method::PATCH
            | reqwest::Method::DELETE
            | reqwest::Method::HEAD
            | reqwest::Method::OPTIONS
    ) {
        return Err("Unsupported HTTP method");
    }
    let url = reqwest::Url::parse(&args.url).map_err(|_| "Invalid HTTP URL")?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err("Invalid HTTP URL");
    }
    let host = url.host_str().ok_or("Invalid HTTP URL")?;
    if !host_allowed(host, allowed) {
        return Err(HOST_NOT_ALLOWED_ERROR);
    }
    if args.body.is_some() && args.body_path.is_some() {
        return Err("body and bodyPath are mutually exclusive");
    }
    if let Some(body) = &args.body {
        validate_body_size(body.len() as u64)?;
    }
    for (name, value) in &args.headers {
        let name = reqwest::header::HeaderName::from_bytes(name.as_bytes())
            .map_err(|_| "Invalid request header")?;
        if name == reqwest::header::HOST
            || name == reqwest::header::CONTENT_LENGTH
            || name == reqwest::header::TRANSFER_ENCODING
        {
            return Err("Request header is managed by mcptools");
        }
        reqwest::header::HeaderValue::from_str(value).map_err(|_| "Invalid request header")?;
    }
    Ok((method, url))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(url: &str) -> RequestArgs {
        RequestArgs {
            method: "GET".into(),
            url: url.into(),
            headers: BTreeMap::new(),
            body: None,
            body_path: None,
        }
    }

    #[test]
    fn hosts_are_exact_and_urls_cannot_add_credentials() {
        let request = args("https://example.com/path");
        assert!(validate(&request, " EXAMPLE.COM, other.example ").is_ok());
        for allowed in [
            "",
            "*.com",
            "example.com.evil",
            "https://example.com",
            "example.com:443",
        ] {
            assert!(validate(&request, allowed).is_err());
        }
        for url in [
            "https://sub.example.com",
            "https://user:secret@example.com",
            "file:///example.com",
            "invalid",
        ] {
            assert!(validate(&args(url), "example.com").is_err());
        }
    }

    #[test]
    fn framing_headers_and_conflicting_bodies_are_rejected_without_values() {
        let mut request = args("https://example.com");
        for name in ["Host", "content-length", "TRANSFER-ENCODING"] {
            request.headers.clear();
            request.headers.insert(name.into(), "secret".into());
            assert_eq!(
                validate(&request, "example.com").unwrap_err(),
                "Request header is managed by mcptools"
            );
        }
        request.headers.clear();
        request
            .headers
            .insert("authorization".into(), "secret\r\nvalue".into());
        assert_eq!(
            validate(&request, "example.com").unwrap_err(),
            "Invalid request header"
        );
        request.headers.clear();
        request.body = Some("body".into());
        request.body_path = Some("path".into());
        assert_eq!(
            validate(&request, "example.com").unwrap_err(),
            "body and bodyPath are mutually exclusive"
        );
        request.body_path = None;
        request.method = "CONNECT".into();
        assert_eq!(
            validate(&request, "example.com").unwrap_err(),
            "Unsupported HTTP method"
        );
    }

    #[test]
    fn fetch_permission_classifies_get_and_head_as_read() {
        for method in ["GET", "get", " Get ", "HEAD", "head"] {
            assert_eq!(fetch_permission(method), PermissionKind::Read);
        }
        for method in [
            "POST", "post", "PUT", "PATCH", "DELETE", "OPTIONS", "UNKNOWN",
        ] {
            assert_eq!(fetch_permission(method), PermissionKind::Write);
        }
    }

    #[test]
    fn normalize_fetch_args_defaults_and_uppercases_method() {
        let args = normalize_fetch_args(FetchArgs {
            method: None,
            url: "https://example.com".into(),
            headers: BTreeMap::new(),
            body: None,
        });
        assert_eq!(args.method, "GET");
        assert!(args.body_path.is_none());

        let args = normalize_fetch_args(FetchArgs {
            method: Some(" post ".into()),
            url: "https://example.com".into(),
            headers: BTreeMap::new(),
            body: Some("hi".into()),
        });
        assert_eq!(args.method, "POST");
        assert_eq!(args.body.as_deref(), Some("hi"));
        assert!(args.body_path.is_none());
    }

    #[test]
    fn resolve_redirect_refuses_disallowed_hosts_and_follows_allowed() {
        let current = reqwest::Url::parse("http://127.0.0.1:8080/start").unwrap();
        let err = resolve_redirect(
            &current,
            302,
            "http://evil.example/secret",
            &reqwest::Method::GET,
            "127.0.0.1",
        )
        .unwrap_err();
        assert!(err.contains("not allowed"), "{err}");

        let target =
            resolve_redirect(&current, 302, "/final", &reqwest::Method::POST, "127.0.0.1").unwrap();
        assert_eq!(target.url.as_str(), "http://127.0.0.1:8080/final");
        assert_eq!(target.method, reqwest::Method::GET);
        assert!(target.drop_body);
        assert!(!target.cross_origin);

        let preserved = resolve_redirect(
            &current,
            307,
            "http://other.example/next",
            &reqwest::Method::POST,
            "127.0.0.1, other.example",
        )
        .unwrap();
        assert_eq!(preserved.method, reqwest::Method::POST);
        assert!(!preserved.drop_body);
        assert!(preserved.cross_origin);
    }

    #[test]
    fn status_text_and_cross_origin_header_stripping() {
        assert_eq!(status_text(200), "OK");
        assert_eq!(status_text(404), "Not Found");
        assert_eq!(status_text(999), "");

        let mut headers = BTreeMap::new();
        headers.insert("Authorization".into(), "Bearer tok".into());
        headers.insert("Cookie".into(), "sid=1".into());
        headers.insert("X-Custom".into(), "keep".into());
        strip_cross_origin_headers(&mut headers);
        assert_eq!(headers.len(), 1);
        assert_eq!(headers.get("X-Custom").map(String::as_str), Some("keep"));
    }

    #[test]
    fn allowlist_denial_and_network_error_messages_are_classified() {
        assert!(is_allowlist_denial(HOST_NOT_ALLOWED_ERROR));
        assert!(is_allowlist_denial(REDIRECT_HOST_NOT_ALLOWED_ERROR));
        assert!(!is_allowlist_denial("HTTP request failed"));
        assert!(!is_allowlist_denial("HTTP request failed or timed out"));

        assert_eq!(send_error_message(false), "HTTP request failed");
        assert_eq!(send_error_message(true), "HTTP request failed or timed out");
        assert_eq!(response_error_message(false), "HTTP response failed");
        assert_eq!(
            response_error_message(true),
            "HTTP response failed or timed out"
        );
    }
}
