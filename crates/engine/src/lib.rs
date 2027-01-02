//! The translation models of PDF Translator.
//!
//! The user chooses one of the [`Model`]s. Both run on this computer and translate English into Spanish:
//!
//! * [`Model::HyMt3`] reads more naturally and needs a graphics card.
//! * [`Model::Opus`] is small and runs on the processor.

mod hymt3;
pub mod models;
mod opus;
pub mod protect;
mod sentences;

use std::path::Path;

pub use models::Model;

/// How to translate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Attempt {
    First,
    /// The first answer failed a check: look for a different one.
    Again,
}

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("the model \"{0}\" is not downloaded yet")]
    NotInstalled(Model),
    #[error(
        "no suitable graphics card was found, and Hy-MT3 needs one. Choose the OPUS model, which runs on the processor"
    )]
    NoGpu,
    #[error(
        "the graphics card has {free_mb} MB of free memory and Hy-MT3 needs about {needed_mb} MB. Close other programs or choose the OPUS model"
    )]
    NotEnoughGpuMemory { free_mb: u64, needed_mb: u64 },
    #[error("the model stopped working: {0}")]
    Failed(String),
}

/// Called several times a second with the part of the work that is done, from 0 to 1. The answer `false` asks
/// the model to stop; the texts it did not finish have no translation then.
pub type Watch<'a> = &'a mut dyn FnMut(f32) -> bool;

/// How often a model that is busy looks whether it should stop.
const LOOK: std::time::Duration = std::time::Duration::from_millis(200);

/// A loaded model.
pub trait Engine {
    fn model(&self) -> Model;

    /// Where it runs, for the user: the name of the graphics card, or the processor.
    fn device(&self) -> String;

    /// Whether `<b>`, `<i>` and similar tags inside a text come back around the right words.
    fn keeps_tags(&self) -> bool;

    /// How many texts to hand over at once for good speed.
    fn batch_size(&self) -> usize;

    /// Translate every text. The answer has one item per text, in order; `None` where the model gave no
    /// complete answer.
    fn translate(
        &self,
        texts: &[String],
        attempt: Attempt,
        watch: Watch<'_>,
    ) -> Result<Vec<Option<String>>, EngineError>;
}

/// Load the model the user chose from `models_dir`.
pub fn load(model: Model, models_dir: &Path) -> Result<Box<dyn Engine>, EngineError> {
    if !model.is_installed(models_dir) {
        return Err(EngineError::NotInstalled(model));
    }
    let dir = model.dir(models_dir);
    Ok(match model {
        Model::HyMt3 => Box::new(hymt3::HyMt3::load(&dir)?),
        Model::Opus => Box::new(opus::Opus::load(&dir)?),
    })
}
