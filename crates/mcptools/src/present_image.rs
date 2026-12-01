use headless_chrome::protocol::cdp::Page::CaptureScreenshotFormatOption;
use mcptools_core::config::TraceSettings;
use mcptools_core::present::{
    chart_svg, expired_images, image_file_name, image_markdown, mermaid_page, parse_chart,
    ImageFormat, PresentError,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const MERMAID_JS: &str = include_str!("../assets/mermaid-11.12.0/mermaid.min.js");
const MERMAID_TIMEOUT_SECONDS: u64 = 60;
const MAX_MERMAID_BYTES: usize = 100_000;
const MERMAID_SVG: &str = "#out svg";

fn render_error(message: impl std::fmt::Display) -> PresentError {
    PresentError::Render {
        message: message.to_string(),
    }
}

pub fn images_dir() -> Result<PathBuf, PresentError> {
    Ok(crate::plan_store::data_dir()
        .map_err(render_error)?
        .join("present"))
}

fn fonts() -> Arc<resvg::usvg::fontdb::Database> {
    static FONTS: OnceLock<Arc<resvg::usvg::fontdb::Database>> = OnceLock::new();
    FONTS
        .get_or_init(|| {
            let mut database = resvg::usvg::fontdb::Database::new();
            database.load_system_fonts();
            Arc::new(database)
        })
        .clone()
}

fn write_image(dir: &Path, bytes: &[u8], format: ImageFormat) -> Result<PathBuf, PresentError> {
    std::fs::create_dir_all(dir).map_err(render_error)?;
    let target = dir.join(image_file_name(bytes, format));
    let mut file = tempfile::NamedTempFile::new_in(dir).map_err(render_error)?;
    std::io::Write::write_all(&mut file, bytes).map_err(render_error)?;
    file.persist(&target)
        .map_err(|err| render_error(err.error))?;
    Ok(target)
}

pub fn render_chart_png(svg: &str, dir: &Path) -> Result<PathBuf, PresentError> {
    let options = resvg::usvg::Options {
        fontdb: fonts(),
        ..resvg::usvg::Options::default()
    };
    let tree = resvg::usvg::Tree::from_str(svg, &options).map_err(render_error)?;
    let size = tree.size().to_int_size();
    let mut pixmap = resvg::tiny_skia::Pixmap::new(size.width(), size.height())
        .ok_or_else(|| render_error("chart size is not renderable"))?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::identity(),
        &mut pixmap.as_mut(),
    );
    let png = pixmap.encode_png().map_err(render_error)?;
    write_image(dir, &png, ImageFormat::Png)
}

fn chrome_required(error: impl std::fmt::Display) -> PresentError {
    render_error(format!(
        "present.mermaid needs Chrome 156+ ({error}). Install current stable Chrome or set CHROME=<path>."
    ))
}

fn mermaid_bytes(source: &str, format: ImageFormat) -> Result<Vec<u8>, PresentError> {
    let deadline = Instant::now() + Duration::from_secs(MERMAID_TIMEOUT_SECONDS);
    let browser =
        crate::md::browser::launch(deadline, MERMAID_TIMEOUT_SECONDS).map_err(chrome_required)?;
    let workspace = tempfile::tempdir().map_err(render_error)?;
    let page = workspace.path().join("mermaid.html");
    std::fs::write(&page, mermaid_page(MERMAID_JS, source)).map_err(render_error)?;
    let url = reqwest::Url::from_file_path(&page)
        .map_err(|()| render_error("cannot build the page URL"))?;
    let tab = browser.new_tab().map_err(render_error)?;
    tab.set_default_timeout(Duration::from_secs(MERMAID_TIMEOUT_SECONDS));
    tab.navigate_to(url.as_str()).map_err(render_error)?;
    tab.wait_for_element("body[data-done], body[data-error]")
        .map_err(render_error)?;
    let failure = tab
        .evaluate("document.body.dataset.error || ''", false)
        .map_err(render_error)?;
    if let Some(message) = failure
        .value
        .as_ref()
        .and_then(Value::as_str)
        .filter(|m| !m.is_empty())
    {
        return Err(render_error(format!(
            "Mermaid cannot render the diagram: {message}"
        )));
    }
    let bytes = match format {
        ImageFormat::Svg => {
            let svg = tab
                .evaluate(
                    &format!("new XMLSerializer().serializeToString(document.querySelector('{MERMAID_SVG}'))"),
                    false,
                )
                .map_err(render_error)?;
            svg.value
                .as_ref()
                .and_then(Value::as_str)
                .ok_or_else(|| render_error("Mermaid returned no SVG"))?
                .as_bytes()
                .to_vec()
        }
        ImageFormat::Png => tab
            .wait_for_element(MERMAID_SVG)
            .map_err(render_error)?
            .capture_screenshot(CaptureScreenshotFormatOption::Png)
            .map_err(render_error)?,
    };
    let _ = tab.close(true);
    Ok(bytes)
}

pub fn render_mermaid(
    source: &str,
    format: ImageFormat,
    dir: &Path,
) -> Result<PathBuf, PresentError> {
    let bytes = mermaid_bytes(source, format)?;
    write_image(dir, &bytes, format)
}

fn image_files(dir: &Path) -> Vec<(String, u64)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let name = entry.file_name().into_string().ok()?;
            let modified = entry.metadata().ok()?.modified().ok()?;
            let millis = modified.duration_since(UNIX_EPOCH).ok()?.as_millis() as u64;
            Some((name, millis))
        })
        .collect()
}

pub fn prune(dir: &Path, settings: &TraceSettings, now_ms: u64) {
    let doomed = expired_images(
        &image_files(dir),
        now_ms,
        settings.max_age_ms(),
        settings.max_files,
    );
    for name in doomed {
        let _ = std::fs::remove_file(dir.join(name));
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct MermaidOpts {
    format: ImageFormat,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64)
}

fn rendered(alt: &str, path: &Path) -> Result<String, PresentError> {
    let path = path
        .to_str()
        .ok_or_else(|| render_error("image path is not UTF-8"))?;
    Ok(json!({"path": path, "markdown": image_markdown(alt, path)}).to_string())
}

pub fn call(op: &str, args: &[Value]) -> Result<String, PresentError> {
    let dir = images_dir()?;
    let missing = |name: &str| PresentError::InvalidArgument {
        message: format!("missing argument: {name}"),
    };
    let (alt, path) = match op {
        "chart" => {
            let (spec, theme) = parse_chart(args.first().ok_or_else(|| missing("spec"))?)?;
            let path = render_chart_png(&chart_svg(&spec, theme)?, &dir)?;
            (spec.title().unwrap_or("chart").to_string(), path)
        }
        "mermaid" => {
            let source = args
                .first()
                .and_then(Value::as_str)
                .ok_or_else(|| missing("source"))?;
            if source.trim().is_empty() {
                return Err(PresentError::EmptyData);
            }
            if source.len() > MAX_MERMAID_BYTES {
                return Err(PresentError::TooLarge {
                    limit: MAX_MERMAID_BYTES,
                });
            }
            let opts: MermaidOpts = match args.get(1) {
                None | Some(Value::Null) => MermaidOpts::default(),
                Some(value) => serde_json::from_value(value.clone()).map_err(|err| {
                    PresentError::InvalidArgument {
                        message: err.to_string(),
                    }
                })?,
            };
            (
                "diagram".to_string(),
                render_mermaid(source, opts.format, &dir)?,
            )
        }
        other => {
            return Err(PresentError::InvalidArgument {
                message: format!("unknown present operation: {other}"),
            })
        }
    };
    prune(&dir, &crate::trace::settings(), now_ms());
    rendered(&alt, &path)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="24"><rect width="40" height="24" fill="#336699"/></svg>"##;

    fn now_ms() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64
    }

    fn settings(retention_days: u64, max_files: usize) -> TraceSettings {
        TraceSettings {
            retention_days,
            max_files,
            payloads: false,
            otlp_endpoint: None,
        }
    }

    fn touch(dir: &Path, name: &str, age: Duration) {
        let path = dir.join(name);
        std::fs::write(&path, b"x").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(SystemTime::now() - age)
            .unwrap();
    }

    #[test]
    fn chart_png_is_a_valid_png_of_the_svg_size() {
        let dir = tempfile::tempdir().unwrap();
        let path = render_chart_png(SVG, dir.path()).unwrap();
        assert_eq!(path.parent().unwrap(), dir.path());
        assert_eq!(path.extension().unwrap(), "png");
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(u32::from_be_bytes(bytes[16..20].try_into().unwrap()), 40);
        assert_eq!(u32::from_be_bytes(bytes[20..24].try_into().unwrap()), 24);
        assert_eq!(render_chart_png(SVG, dir.path()).unwrap(), path);
    }

    #[test]
    fn chart_png_rejects_invalid_svg() {
        let dir = tempfile::tempdir().unwrap();
        assert!(render_chart_png("not svg", dir.path()).is_err());
    }

    #[test]
    fn prune_removes_expired_and_surplus_present_files_only() {
        let dir = tempfile::tempdir().unwrap();
        let day = Duration::from_secs(86_400);
        touch(dir.path(), "present-old.png", day * 30);
        touch(dir.path(), "present-a.png", day);
        touch(dir.path(), "present-b.svg", Duration::from_secs(60));
        touch(dir.path(), "keep.txt", day * 30);
        prune(dir.path(), &settings(7, 1), now_ms());
        let mut left: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(left, vec!["keep.txt", "present-b.svg"]);
    }

    #[test]
    fn real_chrome_mermaid_renders_png_and_svg() {
        let dir = tempfile::tempdir().unwrap();
        let source = "graph TD; A[Start] --> B[End]";
        let png = render_mermaid(source, ImageFormat::Png, dir.path()).unwrap();
        let bytes = std::fs::read(&png).unwrap();
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
        let svg = render_mermaid(source, ImageFormat::Svg, dir.path()).unwrap();
        let text = std::fs::read_to_string(&svg).unwrap();
        assert!(text.contains("<svg") && text.contains("Start"), "{text}");
    }

    #[test]
    fn real_chrome_mermaid_reports_syntax_errors() {
        let dir = tempfile::tempdir().unwrap();
        let error = render_mermaid("graph TD; A-->", ImageFormat::Png, dir.path()).unwrap_err();
        assert!(
            error.to_string().to_lowercase().contains("mermaid"),
            "{error}"
        );
    }
}
