use crate::prelude::{println, *};
use mcptools_core::config::TraceSettings;
use mcptools_core::trace::{
    files_to_prune, newest_first, render_list as render_list_text, render_trace, trace_file_name,
    Trace, TraceId, TraceListOutput,
};
use std::path::Path;
use std::time::UNIX_EPOCH;

#[derive(Debug, clap::Parser)]
#[command(name = "trace")]
#[command(about = "Look up stored execute traces")]
pub struct App {
    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Debug, clap::Subcommand)]
pub enum Commands {
    /// Print one stored trace by its 32-character ID
    Get(GetOptions),

    /// List stored traces, newest first
    List(ListOptions),
}

#[derive(Debug, clap::Args)]
pub struct GetOptions {
    pub trace_id: String,

    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, clap::Args)]
pub struct ListOptions {
    #[arg(long, default_value_t = 20)]
    pub limit: usize,

    #[arg(long)]
    pub json: bool,
}

pub fn settings() -> TraceSettings {
    let file = crate::config::optional()
        .ok()
        .flatten()
        .map(|config| config.mcp)
        .unwrap_or_default();
    TraceSettings::resolve(|name| std::env::var(name).ok(), &file)
}

fn trace_files(dir: &Path) -> Vec<(String, u64)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let name = entry.file_name().into_string().ok()?;
            TraceId::parse(name.strip_suffix(".json")?).ok()?;
            let modified = entry.metadata().ok()?.modified().ok()?;
            let millis = modified.duration_since(UNIX_EPOCH).ok()?.as_millis() as u64;
            Some((name, millis))
        })
        .collect()
}

pub fn read_trace(dir: &Path, id: &TraceId) -> Result<Trace> {
    let path = dir.join(trace_file_name(id.as_str()));
    let bytes = std::fs::read(&path).map_err(|err| match err.kind() {
        std::io::ErrorKind::NotFound => eyre!("trace {} not found", id.as_str()),
        _ => eyre!("cannot read trace {}: {err}", id.as_str()),
    })?;
    serde_json::from_slice(&bytes).map_err(|err| eyre!("trace {} is corrupt: {err}", id.as_str()))
}

pub fn list_traces(dir: &Path, limit: usize) -> Result<TraceListOutput> {
    let traces: Vec<Trace> = trace_files(dir)
        .into_iter()
        .filter_map(|(name, _)| std::fs::read(dir.join(name)).ok())
        .filter_map(|bytes| serde_json::from_slice(&bytes).ok())
        .collect();
    Ok(newest_first(&traces, limit))
}

pub fn render_get(dir: &Path, raw_id: &str, json: bool) -> Result<String> {
    let id = TraceId::parse(raw_id).map_err(|message| eyre!(message))?;
    let trace = read_trace(dir, &id)?;
    if json {
        Ok(serde_json::to_string_pretty(&trace)?)
    } else {
        Ok(render_trace(&trace))
    }
}

pub fn render_list(dir: &Path, limit: usize, json: bool) -> Result<String> {
    let list = list_traces(dir, limit)?;
    if json {
        Ok(serde_json::to_string_pretty(&list)?)
    } else {
        Ok(render_list_text(&list))
    }
}

pub fn prune(dir: &Path, settings: &TraceSettings, now_ms: u64) {
    let doomed = files_to_prune(
        &trace_files(dir),
        now_ms,
        settings.max_age_ms(),
        settings.max_files,
    );
    for name in doomed {
        let _ = std::fs::remove_file(dir.join(name));
    }
}

pub async fn run(app: App, _global: crate::Global) -> Result<()> {
    let dir = crate::sandbox::trace::trace_dir()?;
    let output = match app.command {
        Commands::Get(options) => render_get(&dir, &options.trace_id, options.json)?,
        Commands::List(options) => render_list(&dir, options.limit, options.json)?,
    };
    println!("{output}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcptools_core::trace::{Attempt, Decision, Grants, Origin, Outcome, PermissionKind, Trace};
    use serde_json::json;
    use std::time::{Duration, SystemTime};

    fn id(n: u128) -> String {
        format!("{n:032x}")
    }

    fn trace(n: u128, started: u64) -> Trace {
        Trace {
            trace_id: id(n),
            origin: Origin::Execute,
            started_unix_ms: started,
            grants: Grants::default(),
            attempts: vec![Attempt {
                child_id: format!("{}-0", id(n)),
                sequence: 0,
                tool: "jira_get".to_string(),
                requested_name: None,
                upstream: "builtin".to_string(),
                arguments: serde_json::Value::Null,
                argument_bytes: 3,
                required: PermissionKind::Read,
                grants: Grants::default(),
                decision: Decision::Allowed,
                duration_micros: 9,
                result_bytes: 4,
                outcome: Outcome::Ok,
                error: None,
            }],
            export_error: None,
        }
    }

    fn write(dir: &Path, trace: &Trace) {
        crate::sandbox::trace::save_trace(dir, trace).unwrap();
    }

    fn age(dir: &Path, name: &str, seconds: u64) {
        let file = std::fs::File::options()
            .write(true)
            .open(dir.join(name))
            .unwrap();
        file.set_modified(SystemTime::now() - Duration::from_secs(seconds))
            .unwrap();
    }

    fn now_ms() -> u64 {
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64
    }

    #[test]
    fn prune_removes_expired_and_surplus_trace_files_only() {
        let dir = tempfile::tempdir().unwrap();
        for n in 1..=4 {
            write(dir.path(), &trace(n, n as u64));
        }
        std::fs::write(dir.path().join("notes.txt"), "keep").unwrap();
        age(dir.path(), &format!("{}.json", id(1)), 10 * 86_400);
        age(dir.path(), &format!("{}.json", id(2)), 3 * 3600);
        age(dir.path(), &format!("{}.json", id(3)), 2 * 3600);
        age(dir.path(), &format!("{}.json", id(4)), 3600);
        age(dir.path(), "notes.txt", 30 * 86_400);
        let settings = TraceSettings {
            retention_days: 7,
            max_files: 2,
            payloads: false,
            otlp_endpoint: None,
        };
        prune(dir.path(), &settings, now_ms());
        let mut left: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        let mut expected = vec![
            "notes.txt".to_string(),
            format!("{}.json", id(3)),
            format!("{}.json", id(4)),
        ];
        expected.sort();
        assert_eq!(left, expected);
    }

    #[test]
    fn get_rejects_bad_ids_before_touching_the_filesystem() {
        let missing = Path::new("/nonexistent/mcptools-trace-dir");
        for bad in [
            "../x",
            &id(255).to_uppercase(),
            &id(1)[..31],
            &format!("{}0", id(1)),
        ] {
            let error = render_get(missing, bad, false).unwrap_err().to_string();
            assert!(error.contains("32 lowercase hex"), "{bad}: {error}");
        }
    }

    #[test]
    fn get_prints_json_or_text_and_reports_missing() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), &trace(7, 100));
        let json: serde_json::Value =
            serde_json::from_str(&render_get(dir.path(), &id(7), true).unwrap()).unwrap();
        assert_eq!(json["traceId"], id(7));
        assert_eq!(json["attempts"][0]["tool"], "jira_get");
        let text = render_get(dir.path(), &id(7), false).unwrap();
        assert!(text.contains(&id(7)) && text.contains("jira_get"));
        let error = render_get(dir.path(), &id(8), false)
            .unwrap_err()
            .to_string();
        assert!(error.contains("not found"), "{error}");
    }

    #[test]
    fn list_is_newest_first_limited_and_skips_foreign_files() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), &trace(1, 10));
        write(dir.path(), &trace(2, 30));
        write(dir.path(), &trace(3, 20));
        std::fs::write(dir.path().join("junk.json"), "{").unwrap();
        let listed: serde_json::Value =
            serde_json::from_str(&render_list(dir.path(), 2, true).unwrap()).unwrap();
        let ids: Vec<&str> = listed["traces"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["traceId"].as_str().unwrap())
            .collect();
        assert_eq!(ids, [id(2), id(3)]);
        assert_eq!(listed["traces"][0]["attempts"], json!(1));
        let text = render_list(dir.path(), 10, false).unwrap();
        assert_eq!(text.lines().count(), 3);
        assert!(text.lines().next().unwrap().contains(&id(2)));
        let empty = tempfile::tempdir().unwrap();
        assert_eq!(list_traces(empty.path(), 5).unwrap().traces.len(), 0);
    }
}
