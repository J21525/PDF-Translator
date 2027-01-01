//! The whole way from PDF to PDF, with a stand-in for the model.

use std::cell::RefCell;

use pdf_translator_engine::{Attempt, Model};

use super::*;

/// Answers from a list. `None` in the list is a model that gives up.
struct Fake {
    first: fn(&str) -> Option<String>,
    again: fn(&str) -> Option<String>,
    asked: RefCell<Vec<(Attempt, usize)>>,
}

impl Fake {
    fn new(first: fn(&str) -> Option<String>, again: fn(&str) -> Option<String>) -> Self {
        Fake {
            first,
            again,
            asked: RefCell::default(),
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
        100
    }
    fn translate(
        &self,
        texts: &[String],
        attempt: Attempt,
    ) -> Result<Vec<Option<String>>, EngineError> {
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
    assert!(matches!(result, Err(Error::NoSuchPage(9))));
    let options = Options {
        fonts_dir: Some("no such folder".into()),
        ..Options::default()
    };
    let result = run(&["The first page of the book"], &engine, &options);
    assert!(matches!(result, Err(Error::NoFonts(_))));
}

#[test]
fn stopping_leaves_a_whole_pdf() {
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
    assert!(report.cancelled && report.pages == 0);
    assert_eq!(page_text(&pdf, 1), "The first page of the book");
}

#[test]
fn a_file_is_never_overwritten() {
    let path = std::env::temp_dir().join(format!("pdf-translator-save-{}.pdf", std::process::id()));
    save(&path, b"mine").unwrap();
    assert!(matches!(save(&path, b"new"), Err(Error::OutputExists(_))));
    assert_eq!(fs::read(&path).unwrap(), b"mine");
    fs::remove_file(path).unwrap();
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
