const WORKFLOWS: [(&str, &str); 2] = [
    ("ci.yml", include_str!("../../../.github/workflows/ci.yml")),
    (
        "release.yml",
        include_str!("../../../.github/workflows/release.yml"),
    ),
];

fn is_exact_version(value: &str) -> bool {
    let parts: Vec<&str> = value.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
}

fn toolchain_versions(workflow: &str) -> Vec<Result<&str, String>> {
    let mut lines = workflow.lines().map(str::trim).peekable();
    let mut versions = Vec::new();
    while let Some(line) = lines.next() {
        let Some((_, reference)) = line.split_once("uses: dtolnay/rust-toolchain@") else {
            continue;
        };
        let mut input = None;
        while let Some(next) = lines.next_if(|next| !next.starts_with("- ")) {
            if let Some(value) = next.strip_prefix("toolchain:") {
                input = Some(value.trim().trim_matches(['"', '\'']));
            }
        }
        let version = match (reference, input) {
            ("master", Some(input)) => input,
            (reference, None) => reference,
            (reference, Some(input)) if reference == input => input,
            (reference, Some(input)) => {
                versions.push(Err(format!("@{reference} with toolchain: {input}")));
                continue;
            }
        };
        versions.push(if is_exact_version(version) {
            Ok(version)
        } else {
            Err(format!("floating toolchain: {version}"))
        });
    }
    versions
}

#[test]
fn workflows_install_one_exact_rust_version() {
    let mut pinned = Vec::new();
    let mut problems = Vec::new();
    for (name, workflow) in WORKFLOWS {
        let versions = toolchain_versions(workflow);
        if versions.is_empty() {
            problems.push(format!("{name}: no toolchain step found"));
        }
        for version in versions {
            match version {
                Ok(version) => pinned.push(version),
                Err(problem) => problems.push(format!("{name}: {problem}")),
            }
        }
    }
    assert!(problems.is_empty(), "{problems:#?}");
    assert!(
        pinned.windows(2).all(|pair| pair[0] == pair[1]),
        "toolchain steps disagree: {pinned:?}"
    );
}
