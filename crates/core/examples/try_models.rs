//! Translate a PDF with the model you choose, to try the core before the real command exists (V 0.1.0):
//!
//!     cargo run --release --example try_models -- hy-mt3|opus input.pdf output.pdf MODELS_FOLDER [pages, as 1,2,5]
//!
//! A model that is not in MODELS_FOLDER yet is downloaded first.

use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use pdf_translator_core::engine::{self, Model};
use pdf_translator_core::{Options, translate_pdf};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [model, input, output, models, rest @ ..] = args.as_slice() else {
        for m in Model::ALL {
            println!("{m}: {}", m.description());
        }
        return Err("use: try_models MODEL INPUT.pdf OUTPUT.pdf MODELS_FOLDER [PAGES]".into());
    };
    let model: Model = model.parse()?;
    let models = Path::new(models);
    let options = Options {
        pages: match rest.first() {
            Some(list) => list
                .split(',')
                .map(|n| n.trim().parse())
                .collect::<Result<_, _>>()?,
            None => Vec::new(),
        },
        ..Options::default()
    };
    if !model.is_installed(models) {
        let mut shown = u64::MAX;
        model.download(models, &mut |done, total| {
            let percent = done * 100 / total;
            if percent != shown {
                shown = percent;
                println!("downloading {model}: {percent}%");
            }
        })?;
    }
    let start = Instant::now();
    let engine = engine::load(model, models)?;
    println!(
        "{model} on {}, loaded in {:.1} s",
        engine.device(),
        start.elapsed().as_secs_f32()
    );
    let start = Instant::now();
    let report = translate_pdf(
        Path::new(input),
        Path::new(output),
        engine.as_ref(),
        &options,
        &mut |p| println!("{p:?}"),
        &AtomicBool::new(false),
    )?;
    println!(
        "{report:#?}\ntranslated in {:.1} s",
        start.elapsed().as_secs_f32()
    );
    Ok(())
}
