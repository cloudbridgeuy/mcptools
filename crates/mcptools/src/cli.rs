use crate::prelude::{println, *};
use mcptools_core::cli::{
    check_file, parse_invocation, review_profile, to_argv, CheckedFile, CliFile, CommandPath,
    Reason,
};
use std::path::{Path, PathBuf};

use crate::path_facts::LivePathFacts;

#[derive(Debug, clap::Parser)]
pub struct App {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, clap::Subcommand)]
enum Commands {
    #[command(about = "Check a program's TOML file and print every field that fails")]
    Check { file: PathBuf },
    #[command(about = "Print the JSON schema of a program's TOML file")]
    Schema,
    #[command(about = "Print the exact arguments a call would use, without running the program")]
    Argv {
        #[arg(required = true, help = "Binary name, then subcommand names")]
        command: Vec<String>,
        #[arg(long, help = "JSON object of flag and positional values")]
        input: String,
    },
}

pub fn run(app: App) -> Result<()> {
    match app.command {
        Commands::Check { file } => check(&file),
        Commands::Schema => {
            println!("{}", serde_json::to_string_pretty(&CliFile::json_schema())?);
            Ok(())
        }
        Commands::Argv { command, input } => argv(&command.join(" "), &input),
    }
}

fn load(path: &Path) -> Result<(CliFile, CheckedFile)> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| eyre!("Cannot read {}: {error}", path.display()))?;
    let file =
        CliFile::from_toml(&text).map_err(|error| eyre!("Invalid {}:\n{error}", path.display()))?;
    let checked = check_file(&file, &LivePathFacts)
        .map_err(|errors| eyre!("Invalid {}:\n{errors}", path.display()))?;
    Ok((file, checked))
}

fn check(path: &Path) -> Result<()> {
    let (file, checked) = load(path)?;
    let enabled = checked.profiles.len();
    println!(
        "ok: {} ({enabled} enabled, {} disabled)",
        path.display(),
        file.commands().len() - enabled
    );
    Ok(())
}

fn argv(command: &str, input: &str) -> Result<()> {
    let name = CommandPath::parse(command)?;
    let input =
        serde_json::from_str(input).map_err(|error| eyre!("--input is not JSON: {error}"))?;
    let config = crate::config::path()?;
    let (file, checked) = load(
        &config
            .with_file_name("cli")
            .join(format!("{}.toml", name.words()[0])),
    )?;
    let profile = review_profile(&file, file.resolve(&name).unwrap_or(&name))?;
    let (roots, cwd) = checked
        .sandbox
        .ok_or_else(|| eyre!("sandbox: {}", Reason::MissingSandbox))?;
    let invocation = parse_invocation(&profile, &input, &roots, &cwd, &LivePathFacts)?;
    let argv = to_argv(&invocation)
        .into_iter()
        .map(|arg| arg.into_string())
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|_| eyre!("an argument is not valid UTF-8 and cannot be printed"))?;
    println!("{}", serde_json::to_string(&argv)?);
    Ok(())
}
