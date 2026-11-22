use crate::prelude::*;
use mcptools_core::{images, jev};
use reqwest::header::HeaderValue;
use serde_json::Value;

pub(super) async fn post(
    base_url: &str,
    api_key: &str,
    model: &str,
    body: Value,
) -> Result<(String, &'static str)> {
    let mut url = reqwest::Url::parse(base_url).map_err(|_| eyre!("Invalid Gemini base URL"))?;
    let endpoint = format!("{model}:generateContent");
    url.path_segments_mut()
        .map_err(|_| eyre!("Invalid Gemini base URL"))?
        .pop_if_empty()
        .extend(["v1beta", "models", &endpoint]);
    let mut key = HeaderValue::from_str(api_key).map_err(|_| eyre!("Invalid Gemini API key"))?;
    key.set_sensitive(true);
    let response = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()?
        .post(url)
        .header("x-goog-api-key", key)
        .json(&body)
        .send()
        .await
        .map_err(|error| eyre!("Gemini request failed: {}", error.without_url()))?;
    let status = response.status();
    let text = response
        .text()
        .await
        .map_err(|_| eyre!("Could not read Gemini response (HTTP {status})"))?;
    if !status.is_success() {
        let text = jev::sanitize_error_body(&text, api_key);
        return Err(eyre!("Gemini request failed (HTTP {status}): {text}"));
    }
    let response =
        serde_json::from_str(&text).map_err(|_| eyre!("Invalid Gemini response JSON"))?;
    let (data, format) = images::extract_gemini_image(&response).map_err(|error| eyre!(error))?;
    Ok((data.to_owned(), format))
}
