use super::JsonRpcError;
use mcptools_core::http_request::{
    self, FetchArgs, FetchResponse, RequestArgs, Response, StatArgs, StatOutput,
};
use serde_json::Value;
use std::collections::BTreeMap;
use tokio::io::AsyncReadExt;

fn failure(message: &str) -> JsonRpcError {
    JsonRpcError {
        code: -32603,
        message: message.into(),
        data: None,
    }
}

pub async fn stat(arguments: Option<Value>) -> Result<Value, JsonRpcError> {
    let args: StatArgs = serde_json::from_value(arguments.unwrap_or(Value::Null))
        .map_err(|_| failure("Invalid file_stat arguments"))?;
    let metadata = tokio::fs::metadata(args.path)
        .await
        .map_err(|_| failure("Cannot stat file"))?;
    super::to_dual_result(StatOutput {
        size: metadata.len(),
        is_file: metadata.is_file(),
    })
}

pub async fn request(arguments: Option<Value>) -> Result<Value, JsonRpcError> {
    let environment = std::env::var_os("MCPTOOLS_HTTP_ALLOWED_HOSTS");
    let allowed = allowed_hosts(environment.as_deref(), crate::config::optional())?;
    request_with_allowlist(arguments, &allowed).await
}

pub fn allowed_hosts(
    environment: Option<&std::ffi::OsStr>,
    config: crate::prelude::Result<Option<mcptools_core::config::AppConfig>>,
) -> Result<String, JsonRpcError> {
    let config = config
        .map_err(|_| failure("Cannot load HTTP host allowlist from config"))?
        .unwrap_or_default();
    Ok(config
        .http
        .allowed_hosts(environment.map(|value| value.to_str().unwrap_or_default())))
}

pub async fn request_with_allowlist(
    arguments: Option<Value>,
    allowed: &str,
) -> Result<Value, JsonRpcError> {
    request_with_allowlist_and_timeout(arguments, allowed, crate::tool_timeout(10)).await
}

pub(super) async fn request_with_allowlist_and_timeout(
    arguments: Option<Value>,
    allowed: &str,
    timeout: std::time::Duration,
) -> Result<Value, JsonRpcError> {
    let args: RequestArgs = serde_json::from_value(arguments.unwrap_or(Value::Null))
        .map_err(|_| failure("Invalid http_request arguments"))?;
    let (method, url) = http_request::validate(&args, allowed).map_err(failure)?;
    let response = send_once(
        method,
        url,
        &args.headers,
        args.body.as_deref(),
        args.body_path.as_deref(),
        timeout,
    )
    .await?;
    super::to_dual_result(response)
}

pub async fn fetch(arguments: Option<Value>) -> Result<Value, JsonRpcError> {
    let environment = std::env::var_os("MCPTOOLS_HTTP_ALLOWED_HOSTS");
    let allowed = allowed_hosts(environment.as_deref(), crate::config::optional())?;
    fetch_with_allowlist(arguments, &allowed).await
}

pub async fn fetch_with_allowlist(
    arguments: Option<Value>,
    allowed: &str,
) -> Result<Value, JsonRpcError> {
    let fetch_args: FetchArgs = serde_json::from_value(arguments.unwrap_or(Value::Null))
        .map_err(|_| failure("Invalid fetch arguments"))?;
    let args = http_request::normalize_fetch_args(fetch_args);
    let (mut method, mut url) = http_request::validate(&args, allowed).map_err(failure)?;
    let mut headers = args.headers;
    let mut body = args.body;
    for hops in 0..=http_request::MAX_REDIRECTS {
        let response = send_once(
            method.clone(),
            url.clone(),
            &headers,
            body.as_deref(),
            None,
            crate::tool_timeout(10),
        )
        .await?;
        if http_request::is_redirect_status(response.status) {
            if let Some(location) = response.headers.get("location") {
                if hops == http_request::MAX_REDIRECTS {
                    return Err(failure("Too many HTTP redirects"));
                }
                let next = http_request::resolve_redirect(
                    &url,
                    response.status,
                    location,
                    &method,
                    allowed,
                )
                .map_err(failure)?;
                url = next.url;
                method = next.method;
                if next.drop_body {
                    body = None;
                }
                if next.cross_origin {
                    http_request::strip_cross_origin_headers(&mut headers);
                }
                continue;
            }
        }
        return super::to_dual_result(FetchResponse::from_response(response));
    }
    Err(failure("Too many HTTP redirects"))
}

async fn send_once(
    method: reqwest::Method,
    url: reqwest::Url,
    headers: &BTreeMap<String, String>,
    body: Option<&str>,
    body_path: Option<&str>,
    timeout: std::time::Duration,
) -> Result<Response, JsonRpcError> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(http_request::redirect_policy())
        .timeout(timeout)
        .build()
        .map_err(|_| failure("Cannot create HTTP client"))?;
    let mut request = client.request(method, url);
    for (name, value) in headers {
        request = request.header(name, value);
    }
    if let Some(path) = body_path {
        let metadata = tokio::fs::metadata(path)
            .await
            .map_err(|_| failure("Cannot stat request body file"))?;
        if !metadata.is_file() {
            return Err(failure("Request body path is not a regular file"));
        }
        http_request::validate_body_size(metadata.len()).map_err(failure)?;
        let file = tokio::fs::File::open(path)
            .await
            .map_err(|_| failure("Cannot open request body file"))?;
        let metadata = file
            .metadata()
            .await
            .map_err(|_| failure("Cannot stat request body file"))?;
        if !metadata.is_file() {
            return Err(failure("Request body path is not a regular file"));
        }
        http_request::validate_body_size(metadata.len()).map_err(failure)?;
        let stream =
            futures::stream::try_unfold(file.take(metadata.len()), |mut file| async move {
                let mut buffer = vec![0; 65536];
                let size = file.read(&mut buffer).await?;
                buffer.truncate(size);
                Ok::<_, std::io::Error>((size != 0).then_some((buffer, file)))
            });
        request = request
            .header(reqwest::header::CONTENT_LENGTH, metadata.len())
            .body(reqwest::Body::wrap_stream(stream));
    } else if let Some(body) = body {
        request = request.body(body.to_string());
    }
    let mut response = request
        .send()
        .await
        .map_err(|err| failure(http_request::send_error_message(err.is_timeout())))?;
    let status = response.status().as_u16();
    let headers = response
        .headers()
        .iter()
        .filter(|(name, _)| http_request::selected_response_header(name.as_str()))
        .map(|(name, value)| {
            (
                name.to_string(),
                value.to_str().unwrap_or_default().to_string(),
            )
        })
        .collect();
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|err| failure(http_request::response_error_message(err.is_timeout())))?
    {
        if bytes.len() + chunk.len() > 1024 * 1024 {
            return Err(failure("HTTP response exceeds 1 MiB"));
        }
        bytes.extend_from_slice(&chunk);
    }
    let body = String::from_utf8(bytes).map_err(|_| failure("HTTP response is not UTF-8"))?;
    Ok(Response {
        status,
        headers,
        body,
    })
}
