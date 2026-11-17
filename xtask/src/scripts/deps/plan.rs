use chrono::NaiveDate;
use color_eyre::eyre::{eyre, Result};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BumpKind {
    Compatible,
    Major,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bump {
    pub name: String,
    pub old_req: String,
    pub compatible: String,
    pub latest: String,
    pub kind: BumpKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vulnerability {
    pub id: String,
    pub package: String,
    pub version: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Passed,
    CompatibleFailed { lint_tail: String },
    MajorFailed { lint_tail: String },
}

pub fn branch_name(date: NaiveDate) -> String {
    format!("deps/{}", date.format("%Y-%m-%d"))
}

pub fn worktree_dir(repo_root: &Path, branch: &str) -> PathBuf {
    repo_root.join(".worktrees").join(branch)
}

fn version_parts(version: &str) -> [u64; 3] {
    let trimmed = version.trim_start_matches(|c: char| !c.is_ascii_digit());
    let mut parts = [0; 3];
    for (slot, part) in parts.iter_mut().zip(trimmed.split('.')) {
        let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
        *slot = digits.parse().unwrap_or(0);
    }
    parts
}

pub fn classify(old_req: &str, latest: &str) -> BumpKind {
    let old = version_parts(old_req);
    let new = version_parts(latest);
    let breaking = match old {
        [0, 0, _] => old != new,
        [0, minor, _] => old[0] != new[0] || minor != new[1],
        [major, _, _] => major != new[0],
    };
    if breaking {
        BumpKind::Major
    } else {
        BumpKind::Compatible
    }
}

pub fn parse_upgrade_table(output: &str) -> Vec<Bump> {
    let mut seen = HashSet::new();
    output
        .lines()
        .filter_map(|line| {
            let columns: Vec<&str> = line.split_whitespace().collect();
            let [name, old_req, compatible, latest, new_req, ..] = columns[..] else {
                return None;
            };
            let is_version = |value: &str| value.starts_with(|c: char| c.is_ascii_digit());
            if !(is_version(old_req)
                && is_version(compatible)
                && is_version(latest)
                && is_version(new_req))
                || old_req == new_req
            {
                return None;
            }
            Some(Bump {
                name: name.into(),
                old_req: old_req.into(),
                compatible: compatible.into(),
                latest: latest.into(),
                kind: classify(old_req, latest),
            })
        })
        .filter(|bump| seen.insert((bump.name.clone(), bump.old_req.clone(), bump.latest.clone())))
        .collect()
}

pub fn parse_audit_json(json: &str) -> Result<Vec<Vulnerability>> {
    let value: serde_json::Value = serde_json::from_str(json)?;
    let list = value["vulnerabilities"]["list"]
        .as_array()
        .ok_or_else(|| eyre!("cargo audit output has no vulnerabilities.list"))?;
    let text = |item: &serde_json::Value, group: &str, key: &str| {
        item[group][key].as_str().unwrap_or_default().to_string()
    };
    Ok(list
        .iter()
        .map(|item| Vulnerability {
            id: text(item, "advisory", "id"),
            package: text(item, "package", "name"),
            version: text(item, "package", "version"),
            title: text(item, "advisory", "title"),
        })
        .collect())
}

pub fn audit_db_dir(repo_root: &Path) -> PathBuf {
    repo_root.join("target").join("advisory-db")
}

pub fn audit_vulnerabilities(stdout: &str, stderr: &str) -> Result<Vec<Vulnerability>> {
    if stdout.trim().is_empty() {
        return Err(eyre!("cargo audit produced no output: {}", stderr.trim()));
    }
    parse_audit_json(stdout)
}

pub fn install_hint(tool: &str) -> String {
    format!("{tool} not found. Install with: cargo install {tool} --locked")
}

pub fn strip_ansi(text: &str) -> String {
    let mut stripped = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            stripped.push(c);
            continue;
        }
        if chars.next() == Some('[') {
            for terminator in chars.by_ref() {
                if terminator.is_ascii_alphabetic() {
                    break;
                }
            }
        }
    }
    stripped
}

pub fn tail_lines(text: &str, count: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(count)..].join("\n")
}

fn kind_label(kind: BumpKind) -> &'static str {
    match kind {
        BumpKind::Compatible => "compatible",
        BumpKind::Major => "major",
    }
}

fn bump_line(bump: &Bump) -> String {
    format!("{} {} -> {}", bump.name, bump.old_req, bump.latest)
}

pub fn commit_message(kind: BumpKind, bumps: &[Bump]) -> String {
    let lines: Vec<String> = bumps
        .iter()
        .filter_map(|bump| {
            match kind {
                BumpKind::Compatible if bump.compatible != bump.old_req => {
                    Some((bump.old_req.as_str(), bump.compatible.as_str()))
                }
                BumpKind::Major if bump.kind == BumpKind::Major => {
                    Some((bump.compatible.as_str(), bump.latest.as_str()))
                }
                _ => None,
            }
            .map(|(from, to)| format!("- {} {from} -> {to}", bump.name))
        })
        .collect();
    format!(
        "chore(deps): update {} dependencies\n\n{}\n",
        kind_label(kind),
        lines.join("\n")
    )
}

fn section<T>(title: &str, empty: &str, items: &[T], line: impl Fn(&T) -> String) -> String {
    let body = if items.is_empty() {
        empty.to_string()
    } else {
        items
            .iter()
            .map(|item| format!("- {}", line(item)))
            .collect::<Vec<_>>()
            .join("\n")
    };
    format!("## {title}\n\n{body}\n")
}

fn outcome_section(outcome: &Outcome) -> String {
    match outcome {
        Outcome::Passed => "## Result\n\nLint passed. Changes committed on the deps branch.\n".into(),
        Outcome::CompatibleFailed { lint_tail } => format!(
            "## Result\n\nLint failed after compatible bumps. Nothing committed; worktree left for inspection.\n\n```\n{lint_tail}\n```\n"
        ),
        Outcome::MajorFailed { lint_tail } => format!(
            "## Result\n\nLint failed after major bumps. The compatible commit is kept; major bumps are uncommitted in the worktree.\n\n```\n{lint_tail}\n```\n"
        ),
    }
}

pub fn render_report(
    date: NaiveDate,
    outcome: &Outcome,
    outdated: &[Bump],
    vulnerabilities: &[Vulnerability],
) -> String {
    format!(
        "# Dependency update {}\n\n{}\n{}\n{}",
        date.format("%Y-%m-%d"),
        outcome_section(outcome),
        section("Outdated", "No outdated dependencies.", outdated, |bump| {
            format!("{} ({})", bump_line(bump), kind_label(bump.kind))
        }),
        section(
            "Vulnerabilities",
            "No known vulnerabilities.",
            vulnerabilities,
            |v| format!("{} {} {}: {}", v.id, v.package, v.version, v.title)
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 11, 17).unwrap()
    }

    fn bump(name: &str, old: &str, latest: &str) -> Bump {
        Bump {
            name: name.into(),
            old_req: old.into(),
            compatible: match classify(old, latest) {
                BumpKind::Compatible => latest.into(),
                BumpKind::Major => old.into(),
            },
            latest: latest.into(),
            kind: classify(old, latest),
        }
    }

    #[test]
    fn branch_name_uses_iso_date() {
        assert_eq!(branch_name(date()), "deps/2026-11-17");
    }

    #[test]
    fn worktree_dir_lives_under_repo_worktrees() {
        assert_eq!(
            worktree_dir(Path::new("/r"), "deps/2026-11-17"),
            PathBuf::from("/r/.worktrees/deps/2026-11-17")
        );
    }

    #[test]
    fn classify_minor_and_patch_are_compatible() {
        assert_eq!(classify("1.2.3", "1.9.0"), BumpKind::Compatible);
        assert_eq!(classify("1.2", "1.2.9"), BumpKind::Compatible);
        assert_eq!(classify("^1.2.3", "1.2.4"), BumpKind::Compatible);
    }

    #[test]
    fn classify_major_is_major() {
        assert_eq!(classify("1.2.3", "2.0.0"), BumpKind::Major);
        assert_eq!(classify("=1.2.3", "3.0.0"), BumpKind::Major);
    }

    #[test]
    fn classify_zero_major_minor_change_is_major() {
        assert_eq!(classify("0.6.5", "0.7.0"), BumpKind::Major);
        assert_eq!(classify("0.6.5", "0.6.9"), BumpKind::Compatible);
    }

    #[test]
    fn classify_zero_zero_patch_change_is_major() {
        assert_eq!(classify("0.0.3", "0.0.4"), BumpKind::Major);
    }

    #[test]
    fn parse_upgrade_table_reads_rows_and_classifies() {
        let output = "\
    Checking xtask's dependencies
name      old req compatible latest  new req note
====      ======= ========== ======  ======= ====
clap      4.5.48  4.5.51     4.5.51  4.5.51
regex     1.11.0  1.11.0     2.0.1   2.0.1   incompatible
color-eyre 0.6.5  0.6.5      0.6.5   0.6.5
";
        let bumps = parse_upgrade_table(output);
        assert_eq!(
            bumps,
            vec![
                Bump {
                    name: "clap".into(),
                    old_req: "4.5.48".into(),
                    compatible: "4.5.51".into(),
                    latest: "4.5.51".into(),
                    kind: BumpKind::Compatible
                },
                Bump {
                    name: "regex".into(),
                    old_req: "1.11.0".into(),
                    compatible: "1.11.0".into(),
                    latest: "2.0.1".into(),
                    kind: BumpKind::Major
                },
            ]
        );
    }

    #[test]
    fn parse_upgrade_table_ignores_noise() {
        assert!(parse_upgrade_table("").is_empty());
        assert!(parse_upgrade_table("note: Re-run with --verbose\n").is_empty());
    }

    #[test]
    fn parse_audit_json_extracts_vulnerabilities() {
        let json = r#"{"vulnerabilities":{"found":true,"count":1,"list":[
            {"advisory":{"id":"RUSTSEC-2025-0001","title":"Bad thing"},
             "package":{"name":"foo","version":"1.0.0"}}]}}"#;
        assert_eq!(
            parse_audit_json(json).unwrap(),
            vec![Vulnerability {
                id: "RUSTSEC-2025-0001".into(),
                package: "foo".into(),
                version: "1.0.0".into(),
                title: "Bad thing".into()
            }]
        );
    }

    #[test]
    fn parse_audit_json_empty_list() {
        let json = r#"{"vulnerabilities":{"found":false,"count":0,"list":[]}}"#;
        assert!(parse_audit_json(json).unwrap().is_empty());
    }

    #[test]
    fn parse_audit_json_rejects_garbage() {
        assert!(parse_audit_json("not json").is_err());
    }

    #[test]
    fn install_hint_names_cargo_install() {
        assert_eq!(
            install_hint("cargo-edit"),
            "cargo-edit not found. Install with: cargo install cargo-edit --locked"
        );
    }

    #[test]
    fn tail_lines_keeps_last_lines() {
        assert_eq!(tail_lines("a\nb\nc\nd", 2), "c\nd");
        assert_eq!(tail_lines("a\nb", 5), "a\nb");
    }

    #[test]
    fn commit_message_lists_bumps_by_kind() {
        let bumps = vec![bump("clap", "4.5.48", "4.5.51")];
        let message = commit_message(BumpKind::Compatible, &bumps);
        assert!(message.starts_with("chore(deps): update compatible dependencies"));
        assert!(message.contains("clap 4.5.48 -> 4.5.51"));
        let major = commit_message(BumpKind::Major, &[bump("regex", "1.11.0", "2.0.1")]);
        assert!(major.starts_with("chore(deps): update major dependencies"));
        assert!(major.contains("regex 1.11.0 -> 2.0.1"));
    }

    #[test]
    fn render_report_passed_lists_outdated_and_vulns() {
        let outdated = vec![bump("regex", "1.11.0", "2.0.1")];
        let vulns = vec![Vulnerability {
            id: "RUSTSEC-2025-0001".into(),
            package: "foo".into(),
            version: "1.0.0".into(),
            title: "Bad thing".into(),
        }];
        let report = render_report(date(), &Outcome::Passed, &outdated, &vulns);
        assert!(report.contains("# Dependency update 2026-11-17"));
        assert!(report.contains("Lint passed"));
        assert!(report.contains("regex 1.11.0 -> 2.0.1 (major)"));
        assert!(report.contains("RUSTSEC-2025-0001 foo 1.0.0: Bad thing"));
    }

    #[test]
    fn render_report_without_findings_says_none() {
        let report = render_report(date(), &Outcome::Passed, &[], &[]);
        assert!(report.contains("No outdated dependencies"));
        assert!(report.contains("No known vulnerabilities"));
    }

    #[test]
    fn render_report_compatible_failure_names_stage_and_tail() {
        let outcome = Outcome::CompatibleFailed {
            lint_tail: "error: boom".into(),
        };
        let report = render_report(date(), &outcome, &[bump("clap", "4.5.48", "4.5.51")], &[]);
        assert!(report.contains("Lint failed after compatible bumps"));
        assert!(report.contains("error: boom"));
        assert!(report.contains("clap 4.5.48 -> 4.5.51 (compatible)"));
    }

    #[test]
    fn render_report_major_failure_names_stage() {
        let outcome = Outcome::MajorFailed {
            lint_tail: "error: major".into(),
        };
        let report = render_report(date(), &outcome, &[], &[]);
        assert!(report.contains("Lint failed after major bumps"));
        assert!(report.contains("compatible commit is kept"));
    }

    fn real_bumps() -> Vec<Bump> {
        parse_upgrade_table(include_str!("fixtures/upgrade_dry_run.txt"))
    }

    fn find<'a>(bumps: &'a [Bump], name: &str, old: &str) -> &'a Bump {
        bumps
            .iter()
            .find(|bump| bump.name == name && bump.old_req == old)
            .unwrap_or_else(|| panic!("{name} {old} missing"))
    }

    #[test]
    fn real_upgrade_output_is_deduplicated_across_members() {
        let bumps = real_bumps();
        assert_eq!(bumps.len(), 29);
        assert_eq!(
            bumps.iter().filter(|bump| bump.name == "tempfile").count(),
            1
        );
    }

    #[test]
    fn real_upgrade_output_keeps_compatible_and_latest() {
        let bumps = real_bumps();
        let reqwest = find(&bumps, "reqwest", "0.12.23");
        assert_eq!(reqwest.compatible, "0.12.28");
        assert_eq!(reqwest.latest, "0.13.5");
        assert_eq!(reqwest.kind, BumpKind::Major);
        assert_eq!(find(&bumps, "serde", "1.0.228").kind, BumpKind::Compatible);
        let indicatif = find(&bumps, "indicatif", "0.17");
        assert_eq!(indicatif.compatible, "0.17.11");
        assert_eq!(indicatif.kind, BumpKind::Major);
    }

    #[test]
    fn real_upgrade_output_skips_headers_and_checking_lines() {
        assert!(real_bumps()
            .iter()
            .all(|bump| !["name", "====", "Checking"].contains(&bump.name.as_str())));
    }

    #[test]
    fn real_audit_output_parses() {
        let vulns = parse_audit_json(include_str!("fixtures/audit.json")).unwrap();
        assert_eq!(vulns.len(), 2);
        assert_eq!(vulns[0].id, "RUSTSEC-2026-0204");
        assert_eq!(vulns[0].package, "crossbeam-epoch");
        assert_eq!(vulns[0].version, "0.9.18");
        assert_eq!(vulns[1].package, "h2");
    }

    #[test]
    fn audit_db_dir_is_private_to_repo_target() {
        assert_eq!(
            audit_db_dir(Path::new("/r")),
            PathBuf::from("/r/target/advisory-db")
        );
    }

    #[test]
    fn audit_vulnerabilities_reports_stderr_when_stdout_empty() {
        let error = audit_vulnerabilities("", "error: couldn't fetch advisory database")
            .unwrap_err()
            .to_string();
        assert!(error.contains("couldn't fetch advisory database"));
    }

    #[test]
    fn audit_vulnerabilities_parses_stdout() {
        let vulns = audit_vulnerabilities(include_str!("fixtures/audit.json"), "").unwrap();
        assert_eq!(vulns.len(), 2);
    }

    #[test]
    fn real_compatible_commit_lists_compatible_targets_only() {
        let message = commit_message(BumpKind::Compatible, &real_bumps());
        assert!(message.contains("- anstream 0.6.20 -> 0.6.21"));
        assert!(message.contains("- serde 1.0.228 -> 1.0.229"));
        assert!(!message.contains("scraper"));
        assert!(!message.contains("1.0.0"));
    }

    #[test]
    fn real_major_commit_lists_latest_from_compatible() {
        let message = commit_message(BumpKind::Major, &real_bumps());
        assert!(message.contains("- anstream 0.6.21 -> 1.0.0"));
        assert!(message.contains("- scraper 0.27.0 -> 0.29.0"));
        assert!(!message.contains("serde"));
    }

    #[test]
    fn strip_ansi_removes_color_codes() {
        let real = "\u{1b}[1m\u{1b}[91merror[E0308]\u{1b}[0m\u{1b}[1m: mismatched types\u{1b}[0m";
        assert_eq!(strip_ansi(real), "error[E0308]: mismatched types");
        assert_eq!(strip_ansi("plain"), "plain");
    }
}
