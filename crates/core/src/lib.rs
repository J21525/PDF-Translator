//! Translates a PDF into a new one with the same layout.
//!
//! [`translate_pdf`] reads the text blocks of the pages, has the chosen model translate them and writes them back
//! in their places. Reading and writing is the work of the vendored Celsus crates; the models are in
//! `pdf-translator-engine`.

mod blocks;

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use celsus_core::Language;
use celsus_core::extract::extract_page;
use celsus_core::fonts::FontSet;
use celsus_core::pipeline::{self, PipelineError, cache_key, translate_document};
use celsus_core::render::Issue;
use celsus_core::translate::{TranslateError, TranslationRequest, Translator, Usage};
use celsus_pdf::Document;
pub use pdf_translator_engine as engine;
use pdf_translator_engine::{Engine, EngineError};

#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Pages to translate, counted from 1. Empty means all. The others stay as they are.
    pub pages: Vec<usize>,
    /// Where the fonts to write with are. The system's own folder when it is `None`.
    pub fonts_dir: Option<PathBuf>,
}

/// How far a translation is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    /// Every text of the pages up to `done` is translated.
    Translated { done: usize, pages: usize },
    /// `done` pages are written.
    Written { done: usize, pages: usize },
}

/// What was done, and what was not.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// Pages in the new PDF with their translation.
    pub pages: usize,
    /// Text blocks that were replaced by their translation.
    pub translated: usize,
    /// Texts left in English, with the page they are on.
    pub left: Vec<Left>,
    /// Stopped by the user. The pages that were finished are in the new PDF.
    pub cancelled: bool,
    /// A page that could not be read or written. The pages after it stay in English.
    pub failed: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Left {
    pub page: usize,
    pub why: Why,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// The model gave no usable answer, even when asked twice.
    NoAnswer,
    /// The translation is too long for its place.
    DoesNotFit,
    /// No font has the letters it needs.
    NoFont,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the PDF could not be read: {0}")]
    Pdf(#[from] celsus_pdf::Error),
    #[error("the PDF has no page {0}")]
    NoSuchPage(usize),
    #[error(
        "there is no text to translate. The pages may be scanned pictures, which are not supported yet"
    )]
    NoText,
    #[error("no usable fonts were found in {0}")]
    NoFonts(PathBuf),
    #[error("{0} already exists")]
    OutputExists(PathBuf),
    #[error("the new PDF could not be saved: {0}")]
    Save(#[source] std::io::Error),
    #[error(transparent)]
    Engine(#[from] EngineError),
    #[error("the new PDF could not be written: {0}")]
    Write(String),
}

/// Translate the English PDF `input` into Spanish and save it as `output`, which must not exist yet.
/// Setting `cancel` stops after the texts the model is working on.
pub fn translate_pdf(
    input: &Path,
    output: &Path,
    engine: &dyn Engine,
    options: &Options,
    progress: &mut dyn FnMut(Progress),
    cancel: &AtomicBool,
) -> Result<Report, Error> {
    // Said before the long work, and made sure of again when saving.
    if output.exists() {
        return Err(Error::OutputExists(output.to_owned()));
    }
    let doc = Document::open(input)?;
    let (bytes, report) = translate(&doc, engine, options, progress, cancel)?;
    save(output, &bytes)?;
    Ok(report)
}

/// Write the whole file or nothing, and never over another one.
fn save(output: &Path, bytes: &[u8]) -> Result<(), Error> {
    let mut file = fs::File::create_new(output).map_err(|e| match e.kind() {
        std::io::ErrorKind::AlreadyExists => Error::OutputExists(output.to_owned()),
        _ => Error::Save(e),
    })?;
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(|e| {
            drop(file);
            let _ = fs::remove_file(output);
            Error::Save(e)
        })
}

fn translate(
    doc: &Document,
    engine: &dyn Engine,
    options: &Options,
    progress: &mut dyn FnMut(Progress),
    cancel: &AtomicBool,
) -> Result<(Vec<u8>, Report), Error> {
    let spanish: Language = "es".parse().expect("Spanish is a known language");
    let fonts_dir = options.fonts_dir.clone().unwrap_or_else(system_fonts);
    let fonts = FontSet::for_language(&fonts_dir, &spanish);
    if fonts.is_empty() {
        return Err(Error::NoFonts(fonts_dir));
    }
    let all = doc.pages()?;
    let mut wanted = options.pages.clone();
    wanted.sort_unstable();
    wanted.dedup();
    if let Some(&n) = wanted.iter().find(|&&n| n == 0 || n > all.len()) {
        return Err(Error::NoSuchPage(n));
    }
    if wanted.is_empty() {
        wanted = (1..=all.len()).collect();
    }

    // The translations of many pages are made together, which a graphics card needs to be fast, and kept in
    // memory. Then the pages are written from there.
    let mut cache: BTreeMap<String, String> = BTreeMap::new();
    let mut report = Report::default();
    let mut waiting: Vec<(usize, String)> = Vec::new();
    let mut any_text = false;
    for (i, &n) in wanted.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        // A page that cannot be read is reported when it comes to writing it.
        if let Ok(page) = extract_page(doc, &all[n - 1], n as u32) {
            for block in page.layout.blocks.iter().filter(|b| !b.protected) {
                any_text = true;
                waiting.push((n, block.source()));
            }
        }
        if waiting.len() < engine.batch_size() && i + 1 < wanted.len() {
            continue;
        }
        let texts: Vec<String> = waiting
            .iter()
            .map(|(_, t)| t)
            .filter(|t| !cache.contains_key(&cache_key(&spanish, t)))
            .cloned()
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        let answers: BTreeMap<String, Option<String>> = texts
            .iter()
            .cloned()
            .zip(blocks::translate(engine, &texts)?)
            .collect();
        for (page, text) in waiting.drain(..) {
            // Without an answer the text is written back as it was.
            if let Some(None) = answers.get(&text) {
                report.left.push(Left {
                    page,
                    why: Why::NoAnswer,
                });
            }
            let key = cache_key(&spanish, &text);
            if let Some(answer) = answers.get(&text) {
                cache.insert(key, answer.clone().unwrap_or(text));
            }
        }
        progress(Progress::Translated {
            done: i + 1,
            pages: wanted.len(),
        });
    }
    if !any_text && !cancel.load(Ordering::Relaxed) {
        return Err(Error::NoText);
    }

    let pages = wanted.len();
    let mut written = 0;
    let mut settings = pipeline::Options::new(spanish);
    settings.pages = wanted;
    let (bytes, outcome) = translate_document(
        doc,
        &fonts,
        &NothingLeft,
        &settings,
        &mut cache,
        &mut |p| {
            if let pipeline::Progress::PageDone { .. } = p {
                written += 1;
                progress(Progress::Written {
                    done: written,
                    pages,
                });
            }
        },
        cancel,
    )
    .map_err(|e| match e {
        PipelineError::Pdf(e) => Error::Pdf(e),
        PipelineError::NoFonts => Error::NoFonts(fonts_dir.clone()),
        e => Error::Write(e.to_string()),
    })?;
    report.pages = outcome.pages;
    report.translated = outcome.replaced.saturating_sub(report.left.len());
    report.cancelled = outcome.cancelled;
    report.failed = outcome.failed;
    for (page, issue) in outcome.issues {
        let why = match issue {
            Issue::DoesNotFit { .. } => Why::DoesNotFit,
            Issue::MissingGlyphs { .. } => Why::NoFont,
            Issue::UnknownBlock { .. } => continue,
        };
        report.left.push(Left {
            page: page as usize,
            why,
        });
    }
    report.left.sort_by_key(|l| l.page);
    Ok((bytes, report))
}

fn system_fonts() -> PathBuf {
    if cfg!(windows) {
        let windows = std::env::var_os("WINDIR").unwrap_or_else(|| r"C:\Windows".into());
        PathBuf::from(windows).join("Fonts")
    } else if cfg!(target_os = "macos") {
        "/System/Library/Fonts".into()
    } else {
        "/usr/share/fonts".into()
    }
}

/// Stands where Celsus expects a model. Every text is translated before the writing starts, so being asked for
/// one is a mistake in this crate.
struct NothingLeft;

impl Translator for NothingLeft {
    fn name(&self) -> String {
        "none".into()
    }

    fn translate(
        &self,
        request: &TranslationRequest,
    ) -> Result<(Vec<String>, Usage), TranslateError> {
        Err(TranslateError::Fatal(format!(
            "{} texts were not translated beforehand",
            request.blocks.len()
        )))
    }
}

#[cfg(test)]
mod tests;
