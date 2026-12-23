use super::cli_runner::{read_version, run_cli, CliError, LoadedCli};
use super::cli_shared::CliRunContext;
use crate::mcp::JsonRpcError;
use mcptools_core::cli::{version_matches, CliCatalog, CliFile, Exposure, ToolVersion};
use mcptools_core::gateway::{GatewayTool, ToolSource};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

struct Program {
    file: PathBuf,
    binary: String,
    version: ToolVersion,
    loaded: LoadedCli,
}

#[derive(Default)]
pub struct Programs {
    programs: Vec<Program>,
    pub catalog: CliCatalog,
}

impl Programs {
    pub fn load(dir: &Path, taken: &BTreeSet<String>) -> Self {
        let mut programs = Self::default();
        let files = match program_files(dir) {
            Ok(files) => files,
            Err(error) => {
                std::eprintln!("Cannot read CLI program folder {}: {error}", dir.display());
                return programs;
            }
        };
        for file in files {
            if let Err(reason) = programs.add(&file, taken) {
                std::eprintln!("Skipped CLI program file {}: {reason}", file.display());
            }
        }
        programs
    }

    fn add(&mut self, path: &Path, taken: &BTreeSet<String>) -> Result<(), String> {
        let text = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
        let file = CliFile::from_toml(&text)
            .map_err(|_| "it is not valid; run `mcptools cli check` on it".to_string())?;
        let is_enabled = |exposure| exposure != Exposure::Disabled;
        let loaded = if file.commands().values().any(|c| is_enabled(c.exposure)) {
            let binary = file.binary().as_str();
            let executable = find_executable(binary)
                .ok_or_else(|| format!("`{binary}` is not in an absolute PATH folder"))?;
            Some(LoadedCli::new(&file, &executable).map_err(|error| error.to_string())?)
        } else {
            None
        };
        let profiles = loaded.as_ref().map_or(&[][..], |loaded| &loaded.profiles);
        self.catalog
            .add(&file, profiles, self.programs.len(), taken)
            .map_err(|error| error.to_string())?;
        self.programs.extend(loaded.map(|loaded| Program {
            file: path.to_path_buf(),
            binary: file.binary().to_string(),
            version: file.version().clone(),
            loaded,
        }));
        Ok(())
    }

    pub fn label(&self, index: usize) -> Option<String> {
        let program = self.programs.get(index)?;
        Some(format!("cli:{}", program.binary))
    }

    pub async fn call(
        &self,
        tool: &GatewayTool,
        arguments: &Value,
        run: Option<&CliRunContext>,
    ) -> Result<Value, JsonRpcError> {
        let found = match tool.source {
            ToolSource::Cli(index) => self.programs.get(index),
            ToolSource::Mcp(_) => None,
        };
        let (loaded, profile) = found
            .and_then(|program| {
                let mut profiles = program.loaded.profiles.iter();
                let profile = profiles.find(|p| p.path().to_string() == tool.original_name)?;
                Some((&program.loaded, profile))
            })
            .ok_or_else(|| JsonRpcError {
                code: -32602,
                message: format!("Unknown tool: {}", tool.name),
                data: None,
            })?;
        let output = run_cli(loaded, profile, arguments, run)
            .await
            .map_err(rpc_error)?;
        crate::mcp::tools::to_dual_result(&output)
    }

    pub async fn check_versions(&self) {
        for program in &self.programs {
            let (file, expected) = (program.file.display(), &program.version);
            match read_version(&program.loaded).await {
                Ok(printed) if version_matches(expected, &printed) => {}
                Ok(printed) => {
                    let line = printed.trim().lines().next().unwrap_or_default();
                    let line: String = line.chars().take(200).collect();
                    std::eprintln!("{file}: expected version {expected}, but the program reports {line:?}; its tools still work");
                }
                Err(error) => std::eprintln!(
                    "{file}: cannot check that the version is {expected}: {error}; its tools still work"
                ),
            }
        }
    }
}

fn program_files(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    let entries = match std::fs::read_dir(dir) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries?,
    };
    let mut files = entries
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<std::io::Result<Vec<_>>>()?;
    files.retain(|path| path.extension() == Some(OsStr::new("toml")));
    files.sort();
    Ok(files)
}

fn find_executable(binary: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .filter(|folder| folder.is_absolute())
        .map(|folder| folder.join(binary))
        .find(|path| {
            path.metadata()
                .is_ok_and(|found| found.is_file() && found.permissions().mode() & 0o111 != 0)
        })
}

fn rpc_error(error: CliError) -> JsonRpcError {
    JsonRpcError {
        code: match error {
            CliError::Input(_) => -32602,
            _ => -32603,
        },
        message: error.to_string(),
        data: match error {
            CliError::Signalled { stderr, .. }
            | CliError::UnreadableExit {
                stderr: Some(stderr),
                ..
            } => Some(json!({"stderr": stderr})),
            _ => None,
        },
    }
}
