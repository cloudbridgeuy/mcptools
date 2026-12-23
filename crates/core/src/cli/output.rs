use super::file::OutputMode;
use crate::llm_stream::redact;
use serde::de::IgnoredAny;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputStream {
    Stdout,
    Stderr,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum OutputError {
    #[error("the program's {0} is not valid UTF-8")]
    NotUtf8(OutputStream),
    #[error("the program's stdout is not valid JSON")]
    Malformed,
    #[error("two JSON keys became the same after redaction")]
    KeyCollision,
}

impl std::fmt::Display for OutputStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Stdout => "stdout",
            Self::Stderr => "stderr",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RedactedOutput {
    pub stdout: String,
    pub stderr: String,
    pub error: Option<String>,
}

pub fn is_redactable(credential: &str) -> bool {
    !credential.is_empty()
        && credential.trim() == credential
        && !credential.contains(char::is_control)
}

pub fn redact_cli_output(
    mode: &OutputMode,
    stdout: &[u8],
    stderr: &[u8],
    error: Option<&str>,
    secrets: &[String],
) -> Result<RedactedOutput, OutputError> {
    let mut secrets = secrets.to_vec();
    secrets.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
    let stdout = decode(stdout, OutputStream::Stdout)?;
    let stderr = decode(stderr, OutputStream::Stderr)?;
    Ok(RedactedOutput {
        stdout: match mode {
            OutputMode::Json { .. } => redact_json(stdout, &secrets)?,
            OutputMode::Ndjson { .. } => stdout
                .split_inclusive('\n')
                .map(|line| redact_json(line, &secrets))
                .collect::<Result<_, _>>()?,
            OutputMode::Lines | OutputMode::Text => redact(stdout, &secrets),
        },
        stderr: redact(stderr, &secrets),
        error: error.map(|error| redact(error, &secrets)),
    })
}

fn decode(bytes: &[u8], stream: OutputStream) -> Result<&str, OutputError> {
    std::str::from_utf8(bytes).map_err(|_| OutputError::NotUtf8(stream))
}

fn redact_json(text: &str, secrets: &[String]) -> Result<String, OutputError> {
    if text.trim_ascii().is_empty() {
        return Ok(text.to_string());
    }
    serde_json::from_str::<IgnoredAny>(text).map_err(|_| OutputError::Malformed)?;
    let mut clean = String::with_capacity(text.len());
    let mut object_keys: Vec<HashMap<String, String>> = Vec::new();
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        let (token, after) = rest.split_at(token_length(first, rest));
        rest = after;
        match first {
            '{' => object_keys.push(HashMap::new()),
            '}' => {
                object_keys.pop();
            }
            _ => {}
        }
        if is_structural(first) {
            clean.push_str(token);
            continue;
        }
        let original = if first == '"' {
            serde_json::from_str(token).map_err(|_| OutputError::Malformed)?
        } else {
            token.to_string()
        };
        let redacted = redact(&original, secrets);
        if redacted == original {
            clean.push_str(token);
        } else {
            clean.push_str(&serde_json::Value::from(redacted.as_str()).to_string());
        }
        if !after.trim_ascii_start().starts_with(':') {
            continue;
        }
        let known = object_keys
            .last_mut()
            .and_then(|keys| keys.insert(redacted, original.clone()));
        if known.is_some_and(|known| known != original) {
            return Err(OutputError::KeyCollision);
        }
    }
    Ok(clean)
}

fn is_structural(c: char) -> bool {
    matches!(c, '{' | '}' | '[' | ']' | ',' | ':') || c.is_ascii_whitespace()
}

fn token_length(first: char, text: &str) -> usize {
    if is_structural(first) {
        return 1;
    }
    if first != '"' {
        return text.find(is_structural).unwrap_or(text.len());
    }
    let mut escaped = false;
    text.bytes()
        .skip(1)
        .position(|byte| {
            let closes = byte == b'"' && !escaped;
            escaped = byte == b'\\' && !escaped;
            closes
        })
        .map_or(text.len(), |inner| inner + 2)
}
