use mcptools_core::cli::{
    redact_cli_output, OutputError, OutputMode, OutputStream, RedactedOutput,
};

fn json() -> OutputMode {
    OutputMode::Json {
        flag: None,
        fields: Vec::new(),
    }
}

fn ndjson() -> OutputMode {
    OutputMode::Ndjson { flag: None }
}

fn secrets(values: &[&str]) -> Vec<String> {
    values.iter().map(ToString::to_string).collect()
}

fn stdout(mode: &OutputMode, text: &str, values: &[&str]) -> Result<String, OutputError> {
    redact_cli_output(mode, text.as_bytes(), b"", None, &secrets(values))
        .map(|output| output.stdout)
}

#[test]
fn both_streams_and_the_error_are_redacted() {
    let output = redact_cli_output(
        &OutputMode::Text,
        b"out tok-1",
        b"err tok-1",
        Some("failed with tok-1"),
        &secrets(&["tok-1"]),
    );
    assert_eq!(
        output,
        Ok(RedactedOutput {
            stdout: "out [redacted]".into(),
            stderr: "err [redacted]".into(),
            error: Some("failed with [redacted]".into()),
        })
    );
}

#[test]
fn the_longest_value_is_replaced_first() {
    for values in [["tok", "tok-long"], ["tok-long", "tok"]] {
        assert_eq!(
            stdout(&OutputMode::Lines, "tok-long tok", &values),
            Ok("[redacted] [redacted]".into())
        );
    }
}

#[test]
fn text_that_only_looks_secret_survives() {
    let text = r#"{"keyboard":"ordinary description","token":"bearer of","n":[1.0,true,null]}"#;
    for mode in [OutputMode::Text, OutputMode::Lines, json(), ndjson()] {
        assert_eq!(stdout(&mode, text, &["tok-1"]), Ok(text.into()));
        assert_eq!(stdout(&mode, text, &[]), Ok(text.into()));
    }
}

#[test]
fn json_strings_are_redacted_after_decoding() {
    let secret = "a\"b\\c\nd\u{e9}";
    let text = r#"{ "x": ["pre a\"b\\c\nd\u00e9 post", "\u0061\u0022b\u005cc\u000ad\u00E9"] }"#;
    assert_eq!(
        stdout(&json(), text, &[secret]),
        Ok(r#"{ "x": ["pre [redacted] post", "[redacted]"] }"#.into())
    );
}

#[test]
fn json_keys_and_numbers_are_redacted() {
    assert_eq!(
        stdout(
            &json(),
            r#"{"id-t\u006fk":{"n":12345678901234567890123},"z":1,"a":2}"#,
            &["tok", "12345678901234567890123"]
        ),
        Ok(r#"{"id-[redacted]":{"n":"[redacted]"},"z":1,"a":2}"#.into())
    );
}

#[test]
fn untouched_json_keeps_its_exact_spelling() {
    let text = "{\"z\": 123456789012345678901234567890, \"a\": [1e2, \"\\u0041\", {}]}\n";
    assert_eq!(stdout(&json(), text, &["tok"]), Ok(text.into()));
}

#[test]
fn ndjson_is_redacted_line_by_line() {
    assert_eq!(
        stdout(&ndjson(), "{\"a\":\"t\\u006fk\"}\n\n{\"a\":1}\n", &["tok"]),
        Ok("{\"a\":\"[redacted]\"}\n\n{\"a\":1}\n".into())
    );
    assert_eq!(
        stdout(&ndjson(), "{\"a\":1}\n{\"a\":", &["tok"]),
        Err(OutputError::Malformed)
    );
}

#[test]
fn keys_that_collide_after_redaction_are_refused() {
    assert_eq!(
        stdout(&json(), r#"[{"aa":1,"bbb":2}]"#, &["aa", "bbb"]),
        Err(OutputError::KeyCollision)
    );
    let apart = r#"[{"aa":1},{"aa":{"aa":2}}]"#;
    assert_eq!(
        stdout(&json(), apart, &["aa"]),
        Ok(r#"[{"[redacted]":1},{"[redacted]":{"[redacted]":2}}]"#.into())
    );
}

#[test]
fn malformed_json_is_refused_without_echoing_it() {
    for text in ["{\"a\":\"tok-1\"", "tok-1", "{} {}", r#""\ud800""#] {
        let error = stdout(&json(), text, &["tok-1"]).expect_err(text);
        assert_eq!(error, OutputError::Malformed);
        assert!(!format!("{error} {error:?}").contains("tok"));
    }
}

#[test]
fn empty_structured_output_is_not_malformed() {
    for mode in [json(), ndjson()] {
        assert_eq!(stdout(&mode, "", &["tok"]), Ok(String::new()));
        assert_eq!(stdout(&mode, "\n", &["tok"]), Ok("\n".into()));
    }
}

#[test]
fn bytes_that_are_not_text_are_refused() {
    for (out, err, stream) in [
        (&b"\xff"[..], &b""[..], OutputStream::Stdout),
        (&b""[..], &b"\xff"[..], OutputStream::Stderr),
    ] {
        assert_eq!(
            redact_cli_output(&OutputMode::Text, out, err, None, &secrets(&["tok"])),
            Err(OutputError::NotUtf8(stream))
        );
    }
}

#[test]
fn stderr_is_plain_text_in_every_mode() {
    let output = redact_cli_output(&json(), b"{}", b"warn: tok", None, &secrets(&["tok"]));
    assert_eq!(
        output.map(|output| output.stderr),
        Ok("warn: [redacted]".into())
    );
}
