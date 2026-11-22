#[allow(dead_code)]
mod common;

use serde_json::json;
use std::path::Path;
use std::process::{Command, Output};
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const ENDPOINT: &str = "/v1beta/models/gemini-nano-banana-2.1:generateContent";
const GEMINI_KEY: &str = "gemini-test-key-123";
const GOOGLE_KEY: &str = "google-test-key-456";
const FILE_KEY: &str = "config-test-key-789";

fn cli(dir: &Path, uri: &str) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_mcptools"));
    command
        .env_clear()
        .env("HOME", dir)
        .env("MCPTOOLS_CONFIG", dir.join("config.toml"))
        .env("GEMINI_BASE_URL", uri)
        .env("OPENAI_API_KEY", "wrong-openai-key")
        .env("OPENAI_BASE_URL", uri)
        .env("OPENAI_IMAGES_MODEL", "wrong-openai-model")
        .current_dir(dir);
    command
}

fn error(output: Output) -> String {
    assert!(!output.status.success());
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn image_response() -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({
        "candidates": [{"content": {"parts": [
            {"text": "Here is the image."},
            {"inlineData": {"mimeType": "image/png", "data": "aW1hZ2U="}}
        ]}}]
    }))
}

#[tokio::test]
async fn gemini_generate_selectors_and_key_precedence() {
    let server = MockServer::start().await;
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("config.toml"),
        format!("[images]\napi = 'gemini'\napi_key = '{FILE_KEY}'\nsize = '2K'\n"),
    )
    .unwrap();
    for (selector, key) in [
        ("flag", GEMINI_KEY),
        ("env", GOOGLE_KEY),
        ("file", FILE_KEY),
    ] {
        let mock = Mock::given(method("POST"))
            .and(path(ENDPOINT))
            .and(header("x-goog-api-key", key))
            .and(body_json(json!({
                "contents": [{"parts": [{"text": "an otter"}]}],
                "generationConfig": {
                    "responseModalities": ["TEXT", "IMAGE"],
                    "imageConfig": {"aspectRatio": "16:9", "imageSize": "2K"}
                }
            })))
            .respond_with(image_response())
            .expect(1)
            .mount_as_scoped(&server)
            .await;
        let mut command = cli(dir.path(), &server.uri());
        command.args([
            "images",
            "generate",
            "an otter",
            "--aspect-ratio",
            "16:9",
            "--quality",
            "max",
            "--output",
            "result.png",
            "--json",
        ]);
        match selector {
            "flag" => {
                command
                    .args(["--api", "gemini"])
                    .env("MCPTOOLS_IMAGES_API", "openai")
                    .env("GEMINI_API_KEY", GEMINI_KEY)
                    .env("GOOGLE_API_KEY", GOOGLE_KEY);
            }
            "env" => {
                command
                    .env("MCPTOOLS_IMAGES_API", "gemini")
                    .env("GOOGLE_API_KEY", GOOGLE_KEY);
            }
            _ => {}
        }
        let output = command.output().unwrap();
        let requests = server.received_requests().await.unwrap();
        assert_eq!(requests.last().unwrap().url.path(), ENDPOINT);
        assert!(
            output.status.success(),
            "{selector}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let saved: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(saved["model"], "gemini-nano-banana-2.1");
        assert_eq!(saved["size"], "2K");
        assert_eq!(
            std::fs::read(dir.path().join("result.png")).unwrap(),
            b"image"
        );
        drop(mock);
    }
    let output = cli(dir.path(), &server.uri())
        .args(["config", "check"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[tokio::test]
async fn gemini_mcp_edit_and_vary_send_reference_images() {
    let server = MockServer::start().await;
    let dir = tempfile::tempdir().unwrap();
    let reference = dir.path().join("reference.jpg");
    std::fs::write(&reference, b"reference").unwrap();
    let uri = server.uri();
    let mut mcp = common::spawn_server(&[("MCPTOOLS_CONFIG", "/dev/null")]).unwrap();
    for (id, tool, prompt) in [
        (1, "images_edit", "Change the sky"),
        (
            2,
            "images_vary",
            "Create a variation of this image, preserving subject, style and composition.",
        ),
    ] {
        let mock = Mock::given(method("POST"))
            .and(path(ENDPOINT))
            .and(header("x-goog-api-key", GEMINI_KEY))
            .and(body_json(json!({
                "contents": [{"parts": [
                    {"text": prompt},
                    {"inline_data": {"mime_type": "image/jpeg", "data": "cmVmZXJlbmNl"}}
                ]}],
                "generationConfig": {
                    "responseModalities": ["TEXT", "IMAGE"],
                    "imageConfig": {"aspectRatio": "4:3", "imageSize": "4K"}
                }
            })))
            .respond_with(image_response())
            .expect(1)
            .mount_as_scoped(&server)
            .await;
        let mut args = json!({
            "api": "gemini", "apiKey": GEMINI_KEY, "baseUrl": uri,
            "images": [reference], "quality": "max", "aspectRatio": "4:3",
            "outputDir": dir.path(), "allowSpend": true
        });
        if tool == "images_edit" {
            args["prompt"] = json!(prompt);
        }
        let response = mcp
            .request(json!({
                "jsonrpc": "2.0", "id": id, "method": "tools/call",
                "params": {"name": tool, "arguments": args}
            }))
            .await;
        let file = response["result"]["structuredContent"]["files"][0]
            .as_str()
            .unwrap_or_else(|| panic!("{tool}: {response}"));
        assert_eq!(std::fs::read(file).unwrap(), b"image");
        drop(mock);
    }
}

#[tokio::test]
async fn gemini_reports_sanitized_errors_and_rejects_unsupported_options() {
    let server = MockServer::start().await;
    let dir = tempfile::tempdir().unwrap();
    let command = || {
        let mut command = cli(dir.path(), &server.uri());
        command.env("GEMINI_API_KEY", GEMINI_KEY);
        command
    };
    for (status, body, expected) in [
        (
            403,
            json!({"error": {"message": format!(
                "Denied\u{001b} {GEMINI_KEY} gemini****key-123 Bearer other-secret-token"
            )}}),
            "HTTP 403",
        ),
        (
            200,
            json!({"promptFeedback": {"blockReason": "SAFETY", "blockReasonMessage": GEMINI_KEY}}),
            "safety",
        ),
        (
            200,
            json!({"candidates": [{"content": {"parts": [{"text": GEMINI_KEY}]}}]}),
            "no image part",
        ),
    ] {
        let mock = Mock::given(method("POST"))
            .and(path(ENDPOINT))
            .respond_with(ResponseTemplate::new(status).set_body_json(body))
            .expect(1)
            .mount_as_scoped(&server)
            .await;
        let output = error(
            command()
                .args(["images", "generate", "otter", "--api", "gemini"])
                .output()
                .unwrap(),
        );
        assert!(output.contains(expected), "{output}");
        if status == 403 {
            assert!(
                output.contains("Denied [REDACTED] [REDACTED] Bearer [redacted]"),
                "{output:?}"
            );
        }
        for secret in [GEMINI_KEY, "gemini****key-123", "other-secret-token"] {
            assert!(!output.contains(secret), "{output:?}");
        }
        drop(mock);
    }
    for (option, value, expected) in [
        ("--format", "gif", "gif"),
        ("--format", "svg", "svg"),
        ("--compression", "50", "compression"),
        ("-n", "2", "one image"),
        ("--aspect-ratio", "2:5", "aspect ratio"),
        ("--size", "1024x1024", "image size"),
    ] {
        let output = error(
            command()
                .args([
                    "images", "generate", "otter", "--api", "gemini", option, value,
                ])
                .output()
                .unwrap(),
        );
        assert!(output.contains(expected), "{output}");
    }
    let output = error(
        command()
            .args([
                "images",
                "edit",
                "otter",
                "--api",
                "gemini",
                "--image",
                "missing.png",
                "--mask",
                "missing.png",
            ])
            .output()
            .unwrap(),
    );
    assert!(output.contains("does not support masks"), "{output}");
    assert_eq!(server.received_requests().await.unwrap().len(), 3);
    let help = command()
        .args(["images", "generate", "--api", "gemini", "--help"])
        .env("GOOGLE_API_KEY", GOOGLE_KEY)
        .output()
        .unwrap();
    assert!(help.status.success());
    let help = String::from_utf8(help.stdout).unwrap();
    assert!(help.contains("--aspect-ratio"), "{help}");
    assert!(
        !help.contains(GEMINI_KEY) && !help.contains(GOOGLE_KEY),
        "{help}"
    );
}
