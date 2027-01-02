//! Showing, choosing, downloading and deleting the models.

use std::fs;
use std::path::Path;

use pdf_translator_core::engine::Model;

use crate::screen::{Status, size};
use crate::{Result, ask, can_ask};

pub fn list(dir: &Path) {
    for model in Model::ALL {
        let state = if model.is_installed(dir) {
            "downloaded"
        } else {
            "not downloaded"
        };
        println!("{:<8} {state:<15} {}", model.id(), model.description());
    }
    println!("\nFolder: {}", dir.display());
}

pub fn download(model: Model, dir: &Path) -> Result<()> {
    if model.is_installed(dir) {
        println!("{model} is already downloaded.");
        return Ok(());
    }
    let mut status = Status::new();
    model.download(dir, &mut |done, total| {
        status.show(format!(
            "Downloading {model}: {}% of {}",
            done * 100 / total,
            size(total)
        ));
    })?;
    Ok(())
}

pub fn remove(model: Model, dir: &Path) -> Result<()> {
    let folder = model.dir(dir);
    let mut removed = false;
    // Only the model's own files. Anything else in the folder belongs to someone else.
    for file in model.files() {
        let path = folder.join(file.name);
        for path in [path.with_extension("part"), path] {
            if path.exists() {
                fs::remove_file(&path)?;
                removed = true;
            }
        }
    }
    let _ = fs::remove_dir(&folder);
    println!(
        "{}",
        if removed {
            format!("{model} was deleted.")
        } else {
            format!("{model} is not downloaded.")
        }
    );
    Ok(())
}

/// The model to use when the user did not name one.
pub fn choose(dir: &Path) -> Result<Model> {
    let installed: Vec<Model> = Model::ALL
        .into_iter()
        .filter(|m| m.is_installed(dir))
        .collect();
    if let [only] = installed.as_slice() {
        return Ok(*only);
    }
    if !can_ask() {
        return Err("choose a model with --model hy-mt3 or --model opus".into());
    }
    eprintln!("Which model do you want to use?\n");
    for (i, model) in Model::ALL.into_iter().enumerate() {
        eprintln!("  {}. {:<8} {}", i + 1, model.id(), model.description());
    }
    eprintln!();
    loop {
        let answer = ask("Type 1 or 2:")?;
        match answer.as_str() {
            "1" => return Ok(Model::ALL[0]),
            "2" => return Ok(Model::ALL[1]),
            "" => return Err("no model was chosen".into()),
            other => match other.parse() {
                Ok(model) => return Ok(model),
                Err(_) => continue,
            },
        }
    }
}

/// Download the model if it is missing, with the user's consent.
pub fn ensure(model: Model, dir: &Path, yes: bool) -> Result<()> {
    if model.is_installed(dir) {
        return Ok(());
    }
    let size = size(model.download_bytes());
    if !yes {
        if !can_ask() {
            return Err(format!(
                "{model} is not downloaded yet ({size}). Add --yes to download it, or run: pdf-translator models download {model}"
            )
            .into());
        }
        let answer = ask(&format!(
            "{model} is not downloaded yet. Download {size} now? [y/N]"
        ))?;
        if !matches!(answer.as_str(), "y" | "yes" | "s" | "si" | "sí") {
            return Err("nothing was translated, because the model is missing".into());
        }
    }
    download(model, dir)
}
