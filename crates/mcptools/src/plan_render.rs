use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine;
use headless_chrome::browser::tab::RequestPausedDecision;
use headless_chrome::browser::transport::{SessionId, Transport};
use headless_chrome::protocol::cdp::Fetch::events::RequestPausedEvent;
use headless_chrome::protocol::cdp::Fetch::{FulfillRequest, HeaderEntry, RequestPattern};

use crate::prelude::*;

const RENDER_TIMEOUT_SECONDS: u64 = 60;
const ORIGIN: &str = "http://127.0.0.1";

fn chrome(error: impl std::fmt::Display) -> color_eyre::Report {
    eyre!("{error}")
}

struct Served {
    page_path: String,
    plan_path: String,
    plan: Vec<u8>,
    rev: u64,
}

impl Served {
    fn decide(&self, event: &RequestPausedEvent) -> RequestPausedDecision {
        let url = event.params.request.url.split('?').next().unwrap_or("");
        let path = url.strip_prefix(ORIGIN).unwrap_or("");
        let page = &crate::diagram::serve::PAGE;
        let (content_type, body, rev, status) = if path == self.page_path {
            (
                "text/html; charset=utf-8",
                page.get_file("index.html")
                    .expect("embedded index.html")
                    .contents(),
                None,
                200,
            )
        } else if path == self.plan_path {
            (
                "application/json",
                self.plan.as_slice(),
                Some(self.rev),
                200,
            )
        } else if let Some(file) = path.strip_prefix('/').and_then(|name| page.get_file(name)) {
            (
                mcptools_core::diagram_serve::asset_content_type(path),
                file.contents(),
                None,
                200,
            )
        } else {
            ("text/plain", b"".as_slice(), None, 404)
        };
        let mut headers = vec![HeaderEntry {
            name: "Content-Type".into(),
            value: content_type.into(),
        }];
        if let Some(rev) = rev {
            headers.push(HeaderEntry {
                name: "X-Plan-Rev".into(),
                value: rev.to_string(),
            });
        }
        RequestPausedDecision::Fulfill(FulfillRequest {
            request_id: event.params.request_id.clone(),
            response_code: status,
            response_headers: Some(headers),
            binary_response_headers: None,
            body: Some(base64::engine::general_purpose::STANDARD.encode(body)),
            response_phrase: None,
        })
    }
}

pub fn render_png(token: &str, rev: u64, plan: Vec<u8>) -> Result<Vec<u8>> {
    let deadline = Instant::now() + Duration::from_secs(RENDER_TIMEOUT_SECONDS);
    let browser = crate::md::browser::launch(deadline, RENDER_TIMEOUT_SECONDS)?;
    let tab = browser.new_tab().map_err(chrome)?;
    tab.set_default_timeout(Duration::from_secs(RENDER_TIMEOUT_SECONDS));
    let page_path = format!("/d/{token}");
    let served = Served {
        page_path: page_path.clone(),
        plan_path: format!("/d/{token}/plan.tldr"),
        plan,
        rev,
    };
    tab.enable_fetch(
        Some(&[RequestPattern {
            url_pattern: Some("*".into()),
            resource_Type: None,
            request_stage: None,
        }]),
        None,
    )
    .map_err(chrome)?;
    tab.enable_request_interception(Arc::new(
        move |_: Arc<Transport>, _: SessionId, event: RequestPausedEvent| served.decide(&event),
    ))
    .map_err(chrome)?;
    tab.navigate_to(&format!("{ORIGIN}{page_path}"))
        .map_err(chrome)?;
    tab.wait_for_element(".tl-canvas .tl-shape")
        .map_err(chrome)?;
    let exported = tab
        .evaluate("window.exportPlanPng()", true)
        .map_err(chrome)?;
    let encoded = exported
        .value
        .as_ref()
        .and_then(|value| value.as_str())
        .ok_or_else(|| eyre!("board export returned no PNG"))?;
    let png = base64::engine::general_purpose::STANDARD.decode(encoded)?;
    if !mcptools_core::plan_store::is_png(&png) {
        return Err(eyre!("board export is not a PNG"));
    }
    let _ = tab.close(true);
    Ok(png)
}
