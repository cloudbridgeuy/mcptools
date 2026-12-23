use mcptools_core::cli::{
    check_file, input_schema, version_matches, CliCatalog, CliFile, ToolVersion,
};
use mcptools_core::confine::{FileType, PathError, PathFacts};
use mcptools_core::gateway::ToolSource;
use mcptools_core::ts_decl::tool_declaration;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

struct Facts;

impl PathFacts for Facts {
    fn canonicalize(&self, path: &Path) -> Result<PathBuf, PathError> {
        Ok(path.components().collect())
    }

    fn file_type(&self, path: &Path) -> Result<FileType, PathError> {
        Ok(match path.extension() {
            Some(_) => FileType::File,
            None => FileType::Directory,
        })
    }
}

fn file(binary: &str, commands: &str) -> CliFile {
    CliFile::from_toml(&format!(
        "binary = \"{binary}\"\nversion = \"1\"\n[sandbox]\nallowed_roots = [\"/srv/project\"]\ncwd = \"/srv/project\"\n{commands}"
    ))
    .unwrap()
}

fn add(catalog: &mut CliCatalog, file: &CliFile, taken: &[&str]) -> Result<(), String> {
    let profiles = check_file(file, &Facts).unwrap().profiles;
    let taken: BTreeSet<String> = taken.iter().map(|name| name.to_string()).collect();
    catalog
        .add(file, &profiles, 7, &taken)
        .map_err(|error| error.to_string())
}

fn schema(command: &str, body: &str) -> Value {
    let binary = command.split(' ').next().unwrap();
    let file = file(
        binary,
        &format!("[commands.\"{command}\"]\nexposure = \"read_only\"\n{body}"),
    );
    input_schema(&check_file(&file, &Facts).unwrap().profiles[0])
}

const GH: &str = r#"
[commands."gh pr view"]
exposure = "read_only"
summary = "Show a pull request"
aliases = ["gh pr show"]
[commands."gh run-list"]
exposure = "write"
[commands."gh pr merge"]
aliases = ["gh pr land"]
"#;

#[test]
fn enabled_commands_become_tools_and_disabled_ones_only_refused_names() {
    let mut catalog = CliCatalog::default();
    add(&mut catalog, &file("gh", GH), &[]).unwrap();
    let tools: Vec<_> = catalog
        .tools
        .iter()
        .map(|tool| {
            (
                tool.name.as_str(),
                tool.original_name.as_str(),
                tool.requires_writes,
                tool.requires_spend,
                tool.source,
            )
        })
        .collect();
    assert_eq!(
        tools,
        [
            ("gh_pr_view", "gh pr view", false, false, ToolSource::Cli(7)),
            (
                "gh_run_list",
                "gh run-list",
                true,
                false,
                ToolSource::Cli(7)
            ),
        ]
    );
    assert!(catalog.tools[0]
        .description
        .starts_with("Show a pull request\n"));
    assert_eq!(catalog.aliases["gh_pr_show"], "gh_pr_view");
    assert_eq!(
        catalog.disabled.iter().collect::<Vec<_>>(),
        ["gh_pr_land", "gh_pr_merge"]
    );
}

#[test]
fn a_taken_name_or_alias_skips_the_whole_program() {
    for taken in ["gh_pr_view", "gh_run_list", "gh_pr_show"] {
        let mut catalog = CliCatalog::default();
        let error = add(&mut catalog, &file("gh", GH), &[taken]).unwrap_err();
        assert!(error.contains(taken), "{error}");
        assert!(catalog.tools.is_empty() && catalog.aliases.is_empty());
        assert!(catalog.disabled.is_empty());
    }
}

#[test]
fn a_taken_disabled_name_keeps_the_program_and_the_other_tool() {
    let mut catalog = CliCatalog::default();
    add(&mut catalog, &file("gh", GH), &["gh_pr_merge"]).unwrap();
    assert_eq!(catalog.tools.len(), 2);
    assert!(!catalog.disabled.contains("gh_pr_merge"));
}

#[test]
fn names_that_normalize_alike_collide_within_and_across_programs() {
    let same = "[commands.\"gh a-b\"]\nexposure = \"read_only\"\n[commands.\"gh a b\"]\nexposure = \"read_only\"\n";
    let mut catalog = CliCatalog::default();
    assert!(add(&mut catalog, &file("gh", same), &[]).is_err());
    add(&mut catalog, &file("gh", GH), &[]).unwrap();
    assert!(add(&mut catalog, &file("gh", GH), &[]).is_err());
    assert_eq!(catalog.tools.len(), 2);
}

#[test]
fn the_schema_names_every_input_with_its_type() {
    let schema = schema(
        "tool",
        r#"
double_dash = true
no_subcommands = true
flags = [
  { name = "-s, --state", value = { name = "S", kind = { choice = ["open", "closed"] } }, description = "Filter by state" },
  { name = "--limit", value = { name = "N", kind = "number" } },
  { name = "--label", value = { name = "L", kind = "literal" }, arity = "many" },
  { name = "--quiet" },
]
args = [{ one = { name = "FILE", kind = "file" } }]
"#,
    );
    assert_eq!(schema["type"], "object");
    assert_eq!(schema["additionalProperties"], false);
    assert_eq!(schema["required"], json!(["FILE"]));
    let properties = &schema["properties"];
    assert_eq!(
        properties.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["FILE", "label", "limit", "quiet", "s", "state"]
    );
    assert_eq!(properties["state"]["enum"], json!(["open", "closed"]));
    assert_eq!(properties["state"]["description"], "Filter by state");
    assert_eq!(properties["s"]["description"], "Same as `state`");
    assert_eq!(properties["limit"]["type"], "integer");
    assert_eq!(properties["label"]["type"], "array");
    assert_eq!(properties["label"]["items"]["type"], "string");
    assert_eq!(properties["quiet"]["type"], "boolean");
}

#[test]
fn a_version_matches_a_whole_line_or_one_word_of_the_first_line() {
    for (expected, printed) in [
        (
            "2.62.0",
            "gh version 2.62.0 (2024-11-14)\nhttps://x/v2.62.0\n",
        ),
        ("gh version 2.62.0", "\n gh version 2.62.0 \n"),
        ("1.0.1", "rex v1.0.1"),
        ("v1.0.1", "1.0.1"),
    ] {
        let expected = ToolVersion::parse(expected).unwrap();
        assert!(version_matches(&expected, printed), "{expected} {printed}");
    }
    for (expected, printed) in [
        ("2.62.0", "gh version 2.62.01"),
        ("2.62.0", "gh version 3.0.0\n2.62.0"),
        ("2.62.0", ""),
    ] {
        let expected = ToolVersion::parse(expected).unwrap();
        assert!(!version_matches(&expected, printed), "{expected} {printed}");
    }
}

fn declared(flags: &str) -> String {
    let schema = schema("tool", &format!("flags = [{flags}]\n"));
    tool_declaration("tool", "", &schema, &json!({"type": "object"}))
}

#[test]
fn a_required_flag_with_one_name_is_declared_required() {
    let text = declared(
        r#"
  { name = "--block", required = true, value = { name = "B", kind = "literal" } },
  { name = "-a", required = true },
"#,
    );
    assert!(text.contains("\n  block: string;\n"), "{text}");
    assert!(text.contains("\n  a: true;\n"), "{text}");
}

#[test]
fn a_required_flag_with_two_names_says_to_pass_exactly_one() {
    let text = declared(
        r#"
  { name = "-s, --session", required = true, value = { name = "S", kind = "literal" } },
  { name = "-b, --block", required = true, value = { name = "B", kind = "literal" }, description = "Block to read" },
"#,
    );
    assert!(
        text.contains("  /** Required: pass this or `s`, not both */\n  session?: string;\n"),
        "{text}"
    );
    assert!(
        text.contains(
            "  /**\n   * Block to read\n   * Required: pass this or `b`, not both\n   */\n  block?: string;\n"
        ),
        "{text}"
    );
    assert!(
        text.contains("  /** Same as `session` */\n  s?: string;\n"),
        "{text}"
    );
}

#[test]
fn optional_flags_stay_optional() {
    let text = declared(
        r#"
  { name = "-s, --session", value = { name = "S", kind = "literal" } },
  { name = "--limit", value = { name = "N", kind = "number" } },
"#,
    );
    for member in ["  session?: string;", "  s?: string;", "  limit?: number;"] {
        assert!(text.contains(member), "{text}");
    }
    assert!(!text.contains("Required"), "{text}");
}
