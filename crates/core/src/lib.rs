//! Translates a PDF into a new one with the same layout.
//!
//! [`translate_pdf`] reads the text blocks of the pages, has the chosen model translate them and writes them back
//! in their places. Reading and writing is the work of the vendored Celsus crates; the models are in
//! `pdf-translator-engine`.

mod blocks;
mod paragraphs;
mod resume;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Write};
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

use crate::paragraphs::Found;
use crate::resume::Saved;

#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Pages to translate, counted from 1. Empty means all. The others stay as they are.
    pub pages: Vec<usize>,
    /// Where the fonts to write with are. The system's own folder when it is `None`.
    pub fonts_dir: Option<PathBuf>,
    /// A file to keep finished translations in. If it has some from an earlier run they are used, and it is
    /// deleted when the new PDF is saved. It belongs to one document and one model.
    pub resume: Option<PathBuf>,
}

/// How far a translation is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    /// The text of `done` pages is read.
    Read { done: usize, pages: usize },
    /// So much of the whole text is translated.
    Translated { percent: u8 },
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
    /// Pages with a translation that failed a check, such as a number or a "not" that is missing. One entry for
    /// each text.
    pub doubtful: Vec<usize>,
    /// Stopped by the user. No new PDF was saved.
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
    Pdf(#[source] celsus_pdf::Error),
    #[error(
        "the PDF is protected with a password. Save a copy without the password and translate that"
    )]
    Password,
    #[error("the file is not a PDF")]
    NotPdf,
    #[error("the PDF has no page {page}. Its last page is {last}")]
    NoSuchPage { page: usize, last: usize },
    #[error("the finished translations could not be kept: {0}")]
    Resume(#[source] std::io::Error),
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

impl From<celsus_pdf::Error> for Error {
    fn from(e: celsus_pdf::Error) -> Self {
        match e {
            celsus_pdf::Error::PasswordProtected => Error::Password,
            e => Error::Pdf(e),
        }
    }
}

/// Make sure that `input` can be translated, without a model. Gives the number of pages to translate.
pub fn inspect(input: &Path, options: &Options) -> Result<usize, Error> {
    // The mark of a PDF is allowed to have a little in front of it.
    let mut start = Vec::new();
    let file = fs::File::open(input).map_err(celsus_pdf::Error::from)?;
    file.take(1024)
        .read_to_end(&mut start)
        .map_err(celsus_pdf::Error::from)?;
    if !start.windows(5).any(|w| w == b"%PDF-") {
        return Err(Error::NotPdf);
    }
    let doc = Document::open(input)?;
    fonts(options)?;
    let all = doc.pages()?;
    let wanted = wanted_pages(options, all.len())?;
    let has_text = |&n: &usize| {
        extract_page(&doc, &all[n - 1], n as u32)
            .is_ok_and(|page| page.layout.blocks.iter().any(|b| !b.protected))
    };
    if !wanted.iter().any(has_text) {
        return Err(Error::NoText);
    }
    Ok(wanted.len())
}

/// Translate the English PDF `input` into Spanish and save it as `output`, which must not exist yet.
/// Setting `cancel` stops after the texts the model is working on, and saves no PDF.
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
    if !report.cancelled {
        save(output, &bytes)?;
        Saved::remove(options.resume.as_deref());
    }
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

fn fonts(options: &Options) -> Result<FontSet, Error> {
    let dir = options.fonts_dir.clone().unwrap_or_else(system_fonts);
    let fonts = FontSet::for_language(&dir, &spanish());
    if fonts.is_empty() {
        return Err(Error::NoFonts(dir));
    }
    Ok(fonts)
}

fn spanish() -> Language {
    "es".parse().expect("Spanish is a known language")
}

/// The pages to translate, in order.
fn wanted_pages(options: &Options, last: usize) -> Result<Vec<usize>, Error> {
    let mut wanted = options.pages.clone();
    wanted.sort_unstable();
    wanted.dedup();
    if let Some(&page) = wanted.iter().find(|&&n| n == 0 || n > last) {
        return Err(Error::NoSuchPage { page, last });
    }
    if wanted.is_empty() {
        wanted = (1..=last).collect();
    }
    Ok(wanted)
}

fn translate(
    doc: &Document,
    engine: &dyn Engine,
    options: &Options,
    progress: &mut dyn FnMut(Progress),
    cancel: &AtomicBool,
) -> Result<(Vec<u8>, Report), Error> {
    let spanish = spanish();
    let fonts = fonts(options)?;
    let all = doc.pages()?;
    let wanted = wanted_pages(options, all.len())?;

    let mut found = Vec::new();
    for (i, &n) in wanted.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        // A page that cannot be read is reported when it comes to writing it.
        if let Ok(page) = extract_page(doc, &all[n - 1], n as u32) {
            let blocks = page.layout.blocks.into_iter().filter(|b| !b.protected);
            found.extend(blocks.map(|block| Found { page: n, block }));
        }
        progress(Progress::Read {
            done: i + 1,
            pages: wanted.len(),
        });
    }
    if found.is_empty() && !cancel.load(Ordering::Relaxed) {
        return Err(Error::NoText);
    }
    let paragraphs = paragraphs::group(&found);
    drop(found);

    // The translations of many pages are made together, which a graphics card needs to be fast, and kept in
    // memory. Then the pages are written from there.
    let mut cache: BTreeMap<String, String> = BTreeMap::new();
    let mut report = Report::default();
    let mut saved = Saved::open(options.resume.as_deref()).map_err(Error::Resume)?;
    let whole: usize = paragraphs.iter().map(|p| p.text.len()).sum();
    let mut ready = 0;
    let mut next = 0;
    let mut show = |ready: usize| {
        progress(Progress::Translated {
            percent: (ready * 100 / whole.max(1)) as u8,
        });
    };
    while next < paragraphs.len() && !cancel.load(Ordering::Relaxed) {
        // As many as it takes to have a full group of texts that are new.
        let mut texts = BTreeSet::new();
        let first = next;
        while next < paragraphs.len() && texts.len() < engine.batch_size() {
            let text = &paragraphs[next].text;
            if saved.get(text).is_none() {
                texts.insert(text.clone());
            }
            next += 1;
        }
        let texts: Vec<String> = texts.into_iter().collect();
        if !texts.is_empty() {
            let length: usize = paragraphs[first..next].iter().map(|p| p.text.len()).sum();
            let answers = blocks::translate(engine, &texts, &mut |part| {
                show(ready + (length as f32 * part) as usize);
                !cancel.load(Ordering::Relaxed)
            })?;
            let new = texts
                .into_iter()
                .zip(answers)
                .filter_map(|(text, answer)| Some((text, answer?)))
                .collect();
            saved.add(new).map_err(Error::Resume)?;
            if cancel.load(Ordering::Relaxed) {
                break;
            }
        }
        for p in &paragraphs[first..next] {
            let pieces = saved.get(&p.text).and_then(|answer| p.share(answer));
            match pieces {
                Some(pieces) => {
                    let doubtful = |a: &String| blocks::is_doubtful(engine, &p.text, a);
                    if saved.get(&p.text).is_some_and(doubtful) {
                        report.doubtful.push(p.parts[0].0);
                    }
                    for ((_, source), piece) in p.parts.iter().zip(pieces) {
                        cache.insert(cache_key(&spanish, source), piece);
                    }
                }
                // Without an answer the text is written back as it was.
                None => {
                    for (page, source) in &p.parts {
                        cache.insert(cache_key(&spanish, source), source.clone());
                        report.left.push(Left {
                            page: *page,
                            why: Why::NoAnswer,
                        });
                    }
                }
            }
            ready += p.text.len();
        }
        show(ready);
    }
    if cancel.load(Ordering::Relaxed) {
        report.cancelled = true;
        return Ok((Vec::new(), report));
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
        PipelineError::Pdf(e) => Error::from(e),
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
