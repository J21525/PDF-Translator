//! The terminal command: an English PDF in, a Spanish PDF out.

mod folders;
mod models;
mod pages;
mod screen;
mod translate;

use std::io::{self, IsTerminal, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand};
use pdf_translator_core::engine::Model;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Translate PDF files on your own computer, keeping their layout.
#[derive(Parser)]
#[command(name = "pdf-translator", version, arg_required_else_help = true)]
struct Cli {
    #[command(subcommand)]
    command: Command,
    /// Folder for the translation models, in place of the usual one
    #[arg(
        long,
        global = true,
        value_name = "FOLDER",
        env = "PDF_TRANSLATOR_MODELS",
        hide_env_values = true
    )]
    models_dir: Option<PathBuf>,
}

#[derive(Subcommand)]
enum Command {
    /// Translate a PDF into a new one. The original is never changed
    Translate(TranslateArgs),
    /// Show, download or remove the translation models
    Models {
        #[command(subcommand)]
        action: Option<ModelsAction>,
    },
}

#[derive(Args)]
struct TranslateArgs {
    /// The PDF to translate
    input: PathBuf,
    /// The new PDF [default: the input's name with "-es", in the same folder]
    #[arg(short, long, value_name = "FILE")]
    output: Option<PathBuf>,
    /// hy-mt3 (best quality, needs a graphics card) or opus (light, runs on any computer)
    #[arg(short, long)]
    model: Option<Model>,
    /// Pages to translate, such as 1-5,8. The others stay in English [default: all]
    #[arg(short, long, value_parser = pages::parse)]
    pages: Option<pages::Pages>,
    /// Language of the PDF
    #[arg(long, default_value = "en", value_parser = ["en"])]
    from: String,
    /// Language to translate into
    #[arg(long, default_value = "es", value_parser = ["es"])]
    to: String,
    /// Download the model without asking, if it is missing
    #[arg(short, long)]
    yes: bool,
}

#[derive(Subcommand)]
enum ModelsAction {
    /// Show the models and which ones are downloaded
    List,
    /// Download a model: hy-mt3 or opus
    Download { model: Model },
    /// Delete a downloaded model: hy-mt3 or opus
    Remove { model: Model },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("Error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<ExitCode> {
    let models_dir = match cli.models_dir {
        Some(dir) => dir,
        None => folders::data()?.join("models"),
    };
    match cli.command {
        Command::Translate(args) => return translate::run(args, &models_dir),
        Command::Models { action } => match action.unwrap_or(ModelsAction::List) {
            ModelsAction::List => models::list(&models_dir),
            ModelsAction::Download { model } => models::download(model, &models_dir)?,
            ModelsAction::Remove { model } => models::remove(model, &models_dir)?,
        },
    }
    Ok(ExitCode::SUCCESS)
}

/// Whether there is someone to answer a question.
fn can_ask() -> bool {
    io::stdin().is_terminal() && io::stderr().is_terminal()
}

fn ask(question: &str) -> Result<String> {
    eprint!("{question} ");
    io::stderr().flush()?;
    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;
    Ok(answer.trim().to_lowercase())
}
