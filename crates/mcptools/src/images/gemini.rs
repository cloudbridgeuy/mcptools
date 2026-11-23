use crate::prelude::{eprintln, *};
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

pub(super) fn save(
    b64: &str,
    model: String,
    size: String,
    quality: String,
    returned_format: &str,
    mut output: Option<std::path::PathBuf>,
    output_dir: std::path::PathBuf,
) -> Result<super::SavedOutput> {
    let original = super::decode_b64(b64)?;
    let source = image::ImageFormat::from_extension(returned_format)
        .ok_or_else(|| eyre!("Unsupported Gemini image format: {returned_format}"))?;
    let conversion = match images::gemini_save_action(returned_format, output.as_deref()) {
        images::GeminiSaveAction::Keep => Ok(None),
        images::GeminiSaveAction::Convert(format) => {
            let target = image::ImageFormat::from_extension(format)
                .ok_or_else(|| eyre!("Unsupported image format: {format}"))?;
            image::load_from_memory_with_format(&original, source)
                .and_then(|image| {
                    let mut bytes = std::io::Cursor::new(Vec::new());
                    image.write_to(&mut bytes, target)?;
                    Ok(Some((bytes.into_inner(), format, target)))
                })
                .map_err(|error| format!("Could not convert Gemini image to {format}: {error}"))
        }
        images::GeminiSaveAction::Rename => Err("Unsupported Gemini output extension".into()),
    };
    let (bytes, effective_format, format) = match conversion {
        Ok(Some(converted)) => converted,
        Ok(None) => (original, returned_format, source),
        Err(reason) => {
            if let Some(path) = &mut output {
                let requested = path.clone();
                path.set_extension(images::extension_for_format(returned_format));
                if let Some(clash) =
                    images::gemini_corrected_path_clash(&requested, path, path.exists())
                {
                    return Err(eyre!(clash));
                }
                eprintln!("{reason}. Saving to {}.", path.display());
            }
            (original, returned_format, source)
        }
    };
    let mut saved = super::save_single_image(
        bytes,
        model,
        size,
        quality,
        effective_format.into(),
        output,
        output_dir,
    )?;
    saved.mime_type = Some(format.to_mime_type().into());
    Ok(saved)
}
