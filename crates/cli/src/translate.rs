//! `pdf-translator translate`.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use pdf_translator_core::engine::{self, Model};
use pdf_translator_core::{Error, Left, Options, Progress, Report, Why, inspect, translate_pdf};
use sha2::{Digest, Sha256};

use crate::screen::{Clock, Status, duration};
use crate::{Result, TranslateArgs, folders, models};

/// What programs answer when Ctrl+C ended them.
const STOPPED: u8 = 130;
/// Unfinished translations that nobody came back for are deleted after this time.
const KEEP_UNFINISHED: Duration = Duration::from_secs(30 * 24 * 60 * 60);

pub fn run(args: TranslateArgs, models_dir: &Path) -> Result<ExitCode> {
    let input = &args.input;
    if !input.is_file() {
        return Err(format!("the file {} was not found", input.display()).into());
    }
    let output = args.output.unwrap_or_else(|| default_output(input));
    if output.exists() {
        return Err(format!(
            "{} already exists. Delete it or choose another name with --output",
            output.display()
        )
        .into());
    }
    if let Some(folder) = output.parent().filter(|f| !f.as_os_str().is_empty())
        && !folder.is_dir()
    {
        return Err(format!("the folder {} does not exist", folder.display()).into());
    }
    let mut options = Options {
        pages: args.pages.map(|p| p.0).unwrap_or_default(),
        ..Options::default()
    };
    // Everything that can be wrong with the PDF is said before a model is downloaded or loaded.
    inspect(input, &options)?;

    let model = match args.model {
        Some(model) => model,
        None => models::choose(models_dir)?,
    };
    models::ensure(model, models_dir, args.yes)?;
    options.resume = Some(unfinished(input, model)?);

    let mut status = Status::new();
    status.show(format!("Loading {model}..."));
    let engine = engine::load(model, models_dir)?;
    status.show(format!("Using {model} on {}", engine.device()));
    status.end();

    let cancel = Arc::new(AtomicBool::new(false));
    stop_on_ctrl_c(cancel.clone())?;
    let start = Instant::now();
    let mut clock = Clock::new();
    let report = translate_pdf(
        input,
        &output,
        engine.as_ref(),
        &options,
        &mut |p| status.show(describe(p, &mut clock)),
        &cancel,
    );
    status.end();
    let report = report.map_err(|e| explain(e, &options))?;
    if report.cancelled {
        eprintln!("Stopped. Run the same command again to go on from here.");
        return Ok(ExitCode::from(STOPPED));
    }
    println!(
        "Translated {} in {}: {}",
        count(report.pages, "page"),
        duration(start.elapsed().as_secs_f32()),
        output.display()
    );
    for line in problems(&report) {
        println!("{line}");
    }
    Ok(if report.failed.is_some() {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

/// `book.pdf` becomes `book-es.pdf`.
fn default_output(input: &Path) -> PathBuf {
    let mut name = input.file_stem().map(OsString::from).unwrap_or_default();
    name.push("-es.pdf");
    input.with_file_name(name)
}

/// The file that keeps the finished translations of this PDF by this model. Its name comes from the content, so
/// a changed PDF starts anew and a renamed one goes on.
fn unfinished(input: &Path, model: Model) -> Result<PathBuf> {
    let folder = folders::data()?.join("unfinished");
    fs::create_dir_all(&folder)?;
    delete_old(&folder);
    let mut hash = Sha256::new();
    hash.update(fs::read(input)?);
    hash.update(model.id());
    // Another version may cut or translate the text in another way.
    hash.update(env!("CARGO_PKG_VERSION"));
    let name: String = hash.finalize()[..16]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok(folder.join(name + ".jsonl"))
}

/// These files hold text of the user's documents and should not stay for ever.
fn delete_old(folder: &Path) {
    let Ok(files) = fs::read_dir(folder) else {
        return;
    };
    for file in files.flatten() {
        let path = file.path();
        let old = file.metadata().and_then(|m| m.modified()).is_ok_and(|t| {
            SystemTime::now().duration_since(t).unwrap_or_default() > KEEP_UNFINISHED
        });
        if old && path.extension().is_some_and(|e| e == "jsonl") {
            let _ = fs::remove_file(path);
        }
    }
}

fn stop_on_ctrl_c(cancel: Arc<AtomicBool>) -> Result<()> {
    ctrlc::set_handler(move || {
        if cancel.swap(true, Ordering::Relaxed) {
            std::process::exit(i32::from(STOPPED));
        }
        eprintln!("\nStopping. This can take some seconds...");
    })?;
    Ok(())
}

fn describe(progress: Progress, clock: &mut Clock) -> String {
    match progress {
        Progress::Read { done, pages } => format!("Reading page {done} of {pages}"),
        Progress::Translated { percent } => {
            let left = clock
                .left(percent)
                .map_or(String::new(), |l| format!(", {l}"));
            format!("Translating: {percent}%{left}")
        }
        Progress::Written { done, pages } => format!("Writing page {done} of {pages}"),
    }
}

/// An error in the middle of the work, with what happens to the part that is done.
fn explain(error: Error, options: &Options) -> String {
    let kept = options.resume.as_deref().is_some_and(Path::exists);
    match error {
        Error::Engine(_) | Error::Save(_) if kept => format!(
            "{error}\nThe finished part is kept. Run the same command again to go on from there."
        ),
        e => e.to_string(),
    }
}

fn count(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

/// What stayed in English, one line for each page and reason.
fn problems(report: &Report) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(why) = &report.failed {
        lines.push(format!(
            "Warning: the work stopped early, and the pages after that stayed in English ({why})."
        ));
    }
    if !report.doubtful.is_empty() {
        let mut pages = report.doubtful.clone();
        pages.sort_unstable();
        pages.dedup();
        let pages: Vec<String> = pages.iter().map(usize::to_string).collect();
        lines.push(format!(
            "Please check {}, where a number, a link or a \"not\" may be wrong: page {}",
            count(report.doubtful.len(), "text"),
            pages.join(", ")
        ));
    }
    if report.left.is_empty() {
        return lines;
    }
    let all = report.translated + report.left.len();
    lines.push(format!(
        "{} of {all} stayed in English:",
        count(report.left.len(), "text")
    ));
    let mut groups: BTreeMap<(usize, &str), usize> = BTreeMap::new();
    for Left { page, why } in &report.left {
        let why = match why {
            Why::NoAnswer => "the model gave no usable translation",
            Why::DoesNotFit => "the translation is too long for its place",
            Why::NoFont => "no font has the letters it needs",
        };
        *groups.entry((*page, why)).or_default() += 1;
    }
    for ((page, why), n) in groups {
        lines.push(format!("  page {page}: {} ({why})", count(n, "text")));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_new_pdf_is_named_after_the_old_one() {
        let name = |input: &str| default_output(Path::new(input));
        assert_eq!(name("a/book.pdf"), Path::new("a/book-es.pdf"));
        assert_eq!(name("my.old.book.PDF"), Path::new("my.old.book-es.pdf"));
    }

    #[test]
    fn what_stayed_in_english_is_listed_by_page() {
        let left = |page, why| Left { page, why };
        let report = Report {
            pages: 9,
            translated: 97,
            left: vec![
                left(2, Why::NoAnswer),
                left(2, Why::NoAnswer),
                left(7, Why::DoesNotFit),
            ],
            ..Report::default()
        };
        assert_eq!(
            problems(&report),
            [
                "3 texts of 100 stayed in English:",
                "  page 2: 2 texts (the model gave no usable translation)",
                "  page 7: 1 text (the translation is too long for its place)",
            ]
        );
        assert!(problems(&Report::default()).is_empty());
        let report = Report {
            doubtful: vec![4, 2, 4],
            ..Report::default()
        };
        let lines = problems(&report);
        assert!(lines[0].starts_with("Please check 3 texts") && lines[0].ends_with("page 2, 4"));
    }

    #[test]
    fn another_model_does_not_use_the_same_unfinished_file() {
        let input = std::env::temp_dir().join(format!("pdf-translator-cli-{}", std::process::id()));
        fs::write(&input, b"one").unwrap();
        let first = unfinished(&input, Model::Opus).unwrap();
        assert_eq!(first, unfinished(&input, Model::Opus).unwrap());
        assert_ne!(first, unfinished(&input, Model::HyMt3).unwrap());
        fs::write(&input, b"two").unwrap();
        assert_ne!(first, unfinished(&input, Model::Opus).unwrap());
        fs::remove_file(input).unwrap();
    }
}
