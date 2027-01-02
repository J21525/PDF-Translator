//! The whole way from PDF to PDF, with a stand-in for the model.

use std::cell::RefCell;

use pdf_translator_engine::{Attempt, Model, Watch};

use super::*;

/// Answers from a list. `None` in the list is a model that gives up.
struct Fake {
    first: fn(&str) -> Option<String>,
    again: fn(&str) -> Option<String>,
    asked: RefCell<Vec<(Attempt, usize)>>,
    batch: usize,
}

impl Fake {
    fn new(first: fn(&str) -> Option<String>, again: fn(&str) -> Option<String>) -> Self {
        Fake {
            first,
            again,
            asked: RefCell::default(),
            batch: 100,
        }
    }
}

impl Engine for Fake {
    fn model(&self) -> Model {
        Model::Opus
    }
    fn device(&self) -> String {
        "test".into()
    }
    fn keeps_tags(&self) -> bool {
        false
    }
    fn batch_size(&self) -> usize {
        self.batch
    }
    fn translate(
        &self,
        texts: &[String],
        attempt: Attempt,
        watch: Watch<'_>,
    ) -> Result<Vec<Option<String>>, EngineError> {
        watch(1.0);
        self.asked.borrow_mut().push((attempt, texts.len()));
        let answer = match attempt {
            Attempt::First => self.first,
            Attempt::Again => self.again,
        };
        Ok(texts.iter().map(|t| answer(t)).collect())
    }
}

fn spanish(text: &str) -> Option<String> {
    Some(match text {
        "The first page of the book" => "La primera página del libro".into(),
        "The second page of the book" => "La segunda página del libro".into(),
        "It was written in 1859 by hand" => "Fue escrito a mano en 1859".into(),
        other => panic!("unexpected text {other:?}"),
    })
}

/// A PDF with one line of text on each page. An empty text makes an empty page.
fn book(pages: &[&str]) -> Document {
    let kids: Vec<String> = (0..pages.len())
        .map(|i| format!("{} 0 R", 4 + 2 * i))
        .collect();
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        format!(
            "<< /Type /Pages /Kids [{}] /Count {} >>",
            kids.join(" "),
            pages.len()
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
    ];
    for (i, text) in pages.iter().enumerate() {
        let content = format!("BT /F1 14 Tf 72 700 Td ({text}) Tj ET");
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>",
            5 + 2 * i
        ));
        objects.push(format!(
            "<< /Length {} >>\nstream\n{content}\nendstream",
            content.len()
        ));
    }
    let mut pdf = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (i, o) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        pdf.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
    }
    let xref = pdf.len();
    pdf.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
    );
    for o in offsets {
        pdf.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    Document::load(pdf).unwrap()
}

fn page_text(pdf: &[u8], n: usize) -> String {
    let doc = Document::load(pdf.to_vec()).unwrap();
    let page = &doc.pages().unwrap()[n - 1];
    let blocks = extract_page(&doc, page, n as u32).unwrap().layout.blocks;
    blocks
        .iter()
        .map(|b| b.plain())
        .collect::<Vec<_>>()
        .join("\n")
}

fn run(pages: &[&str], engine: &Fake, options: &Options) -> Result<(Vec<u8>, Report), Error> {
    translate(
        &book(pages),
        engine,
        options,
        &mut |_| {},
        &AtomicBool::new(false),
    )
}

#[test]
fn every_page_is_translated_and_a_repeated_text_only_once() {
    let engine = Fake::new(spanish, |_| panic!("nothing was wrong"));
    let first = "The first page of the book";
    let (pdf, report) = run(
        &[first, "The second page of the book", first],
        &engine,
        &Options::default(),
    )
    .unwrap();
    assert_eq!(page_text(&pdf, 1), "La primera página del libro");
    assert_eq!(page_text(&pdf, 2), "La segunda página del libro");
    assert_eq!(page_text(&pdf, 3), "La primera página del libro");
    assert_eq!((report.pages, report.translated), (3, 3));
    assert!(report.left.is_empty() && report.failed.is_none() && !report.cancelled);
    assert_eq!(*engine.asked.borrow(), [(Attempt::First, 2)]);
}

#[test]
fn only_the_pages_asked_for_change() {
    let engine = Fake::new(spanish, |_| None);
    let options = Options {
        pages: vec![2],
        ..Options::default()
    };
    let pages = ["The first page of the book", "The second page of the book"];
    let (pdf, report) = run(&pages, &engine, &options).unwrap();
    assert_eq!(page_text(&pdf, 1), "The first page of the book");
    assert_eq!(page_text(&pdf, 2), "La segunda página del libro");
    assert_eq!(report.pages, 1);
}

#[test]
fn a_lost_number_is_asked_for_again() {
    let engine = Fake::new(
        |_| Some("Fue escrito a mano en mil ochocientos".into()),
        spanish,
    );
    let (pdf, report) = run(
        &["It was written in 1859 by hand"],
        &engine,
        &Options::default(),
    )
    .unwrap();
    assert_eq!(page_text(&pdf, 1), "Fue escrito a mano en 1859");
    assert!(report.left.is_empty());
}

#[test]
fn a_text_without_an_answer_stays_and_is_reported() {
    let engine = Fake::new(|_| None, |_| None);
    let (pdf, report) = run(
        &["The first page of the book"],
        &engine,
        &Options::default(),
    )
    .unwrap();
    assert_eq!(page_text(&pdf, 1), "The first page of the book");
    assert_eq!(report.translated, 0);
    assert_eq!(
        report.left,
        [Left {
            page: 1,
            why: Why::NoAnswer
        }]
    );
}

#[test]
fn what_cannot_be_translated_is_an_error() {
    let engine = Fake::new(spanish, spanish);
    assert!(matches!(
        run(&[""], &engine, &Options::default()),
        Err(Error::NoText)
    ));
    let options = Options {
        pages: vec![9],
        ..Options::default()
    };
    let result = run(&["The first page of the book"], &engine, &options);
    assert!(matches!(
        result,
        Err(Error::NoSuchPage { page: 9, last: 1 })
    ));
    let options = Options {
        fonts_dir: Some("no such folder".into()),
        ..Options::default()
    };
    let result = run(&["The first page of the book"], &engine, &options);
    assert!(matches!(result, Err(Error::NoFonts(_))));
}

#[test]
fn stopping_gives_no_pdf() {
    let engine = Fake::new(spanish, spanish);
    let doc = book(&["The first page of the book"]);
    let (pdf, report) = translate(
        &doc,
        &engine,
        &Options::default(),
        &mut |_| {},
        &AtomicBool::new(true),
    )
    .unwrap();
    assert!(report.cancelled && report.pages == 0 && pdf.is_empty());
    assert!(engine.asked.borrow().is_empty());
}

#[test]
fn a_file_is_never_overwritten() {
    let path = std::env::temp_dir().join(format!("pdf-translator-save-{}.pdf", std::process::id()));
    save(&path, b"mine").unwrap();
    assert!(matches!(save(&path, b"new"), Err(Error::OutputExists(_))));
    assert_eq!(fs::read(&path).unwrap(), b"mine");
    fs::remove_file(path).unwrap();
}

fn temporary(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("pdf-translator-{name}-{}", std::process::id()))
}

#[test]
fn a_stopped_translation_goes_on_where_it_was() {
    let resume = temporary("goes-on");
    let output = temporary("goes-on.pdf");
    let input = temporary("goes-on-input.pdf");
    fs::write(&input, include_bytes!("../../../tests/pdfs/sample.pdf")).unwrap();
    let options = Options {
        resume: Some(resume.clone()),
        ..Options::default()
    };
    // Passes the checks: nothing is missing, and it has enough words that say "no".
    let same = |t: &str| Some(format!("{t} no no"));
    let mut stop = Fake::new(same, same);
    stop.batch = 5;
    let cancel = AtomicBool::new(false);
    let mut watch = |p| {
        if matches!(p, Progress::Translated { percent: 1.. }) {
            cancel.store(true, Ordering::Relaxed);
        }
    };
    let report = translate_pdf(&input, &output, &stop, &options, &mut watch, &cancel).unwrap();
    assert!(report.cancelled && !output.exists() && resume.exists());
    assert_eq!(stop.asked.borrow()[0], (Attempt::First, 5));

    let go_on = Fake::new(same, same);
    let cancel = AtomicBool::new(false);
    let report = translate_pdf(&input, &output, &go_on, &options, &mut |_| {}, &cancel).unwrap();
    assert!(!report.cancelled && output.exists() && !resume.exists());

    let fresh = Fake::new(same, same);
    let doc = Document::open(&input).unwrap();
    translate(&doc, &fresh, &Options::default(), &mut |_| {}, &cancel).unwrap();
    assert_eq!(
        go_on.asked.borrow()[0].1 + 5,
        fresh.asked.borrow()[0].1,
        "the five that were ready are not asked for again"
    );
    fs::remove_file(input).unwrap();
    fs::remove_file(output).unwrap();
}

#[test]
fn a_paragraph_over_two_columns_is_one_text() {
    let doc = Document::load(include_bytes!("../../../tests/pdfs/sample.pdf").to_vec()).unwrap();
    let page = &doc.pages().unwrap()[0];
    let found: Vec<Found> = extract_page(&doc, page, 1)
        .unwrap()
        .layout
        .blocks
        .into_iter()
        .filter(|b| !b.protected)
        .map(|block| Found { page: 1, block })
        .collect();
    let paragraphs = paragraphs::group(&found);
    let split: Vec<_> = paragraphs.iter().filter(|p| p.parts.len() > 1).collect();
    assert_eq!(split.len(), 1, "{split:#?}");
    assert!(
        split[0]
            .text
            .contains("Our oldest cultivated plants, such as wheat")
    );
    assert_eq!(split[0].parts.len(), 2);
}

#[test]
fn a_mistake_that_stays_is_reported() {
    let engine = Fake::new(
        |_| Some("Fue escrito a mano".into()),
        |_| Some("Fue escrito a mano".into()),
    );
    let pages = ["It was written in 1859 by hand"];
    let (pdf, report) = run(&pages, &engine, &Options::default()).unwrap();
    assert_eq!(page_text(&pdf, 1), "Fue escrito a mano");
    assert_eq!(report.doubtful, [1]);
    assert!(report.left.is_empty());
}

#[test]
fn a_changed_link_is_asked_for_again() {
    let engine = Fake::new(
        |_| Some("Visite www.ejemplo.org hoy mismo".into()),
        |_| Some("Visite www.example.org hoy mismo".into()),
    );
    let pages = ["Please visit www.example.org today"];
    let (pdf, _) = run(&pages, &engine, &Options::default()).unwrap();
    assert_eq!(page_text(&pdf, 1), "Visite www.example.org hoy mismo");
}

#[test]
fn a_file_is_inspected_without_a_model() {
    let input = temporary("inspect.pdf");
    fs::write(&input, include_bytes!("../../../tests/pdfs/sample.pdf")).unwrap();
    assert_eq!(inspect(&input, &Options::default()).unwrap(), 2);
    let options = Options {
        pages: vec![3],
        ..Options::default()
    };
    let error = inspect(&input, &options).unwrap_err();
    assert!(matches!(error, Error::NoSuchPage { page: 3, last: 2 }));
    fs::write(&input, b"this is not a PDF").unwrap();
    let error = inspect(&input, &Options::default()).unwrap_err();
    assert!(matches!(error, Error::NotPdf));
    fs::remove_file(input).unwrap();
}

/// Its title reaches a little into the second column, and the paragraphs of the first are still running text.
#[test]
fn a_paragraph_under_a_long_title_is_one_text() {
    let doc = Document::load(include_bytes!("../../../tests/pdfs/sample.pdf").to_vec()).unwrap();
    let page = &doc.pages().unwrap()[0];
    let blocks = extract_page(&doc, page, 1).unwrap().layout.blocks;
    let first = blocks
        .iter()
        .find(|b| b.plain().starts_with("It seems pretty clear"))
        .unwrap();
    assert!(!first.source().contains('\n'));
    assert!(first.source().contains("for <i>many generations</i>."));
}
