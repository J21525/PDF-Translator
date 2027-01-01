//! OPUS-MT small on the processor, through CTranslate2.

use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use ct2rs::tokenizers::sentencepiece::Tokenizer;
use ct2rs::{ComputeType, Config, TranslationOptions, Translator};

use crate::sentences;
use crate::{Attempt, Engine, EngineError, Model};

/// Sentences translated together by one worker.
const BATCH: usize = 8;
/// Every worker takes about 200 MB.
const MOST_WORKERS: usize = 8;

/// One model per worker. CTranslate2 can share a single one, but in version 4.9.2 the copies it makes for the
/// other workers are damaged: they crash or never stop writing.
pub struct Opus {
    workers: Vec<Translator<Tokenizer>>,
}

fn failed(e: impl std::fmt::Display) -> EngineError {
    EngineError::Failed(e.to_string())
}

impl Opus {
    pub fn load(dir: &Path) -> Result<Self, EngineError> {
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        Self::with_workers(dir, threads.min(MOST_WORKERS))
    }

    fn with_workers(dir: &Path, workers: usize) -> Result<Self, EngineError> {
        let config = Config {
            compute_type: ComputeType::INT8,
            num_threads_per_replica: 1,
            ..Config::default()
        };
        let workers = (0..workers.max(1))
            .map(|_| {
                let tokenizer = Tokenizer::new(dir).map_err(failed)?;
                Translator::with_tokenizer(dir, tokenizer, &config).map_err(failed)
            })
            .collect::<Result<_, _>>()?;
        Ok(Opus { workers })
    }

    /// The translations of `sources`, in order.
    fn sentences(
        &self,
        sources: &[&str],
        options: &TranslationOptions<String, String>,
    ) -> Result<Vec<String>, EngineError> {
        // Sentences of the same length go together, the longest first, so that no worker waits for another.
        let mut order: Vec<usize> = (0..sources.len()).collect();
        order.sort_by_key(|&i| std::cmp::Reverse(sources[i].len()));
        let batches: Vec<&[usize]> = order.chunks(BATCH).collect();
        let next = AtomicUsize::new(0);
        let answers = Mutex::new(vec![String::new(); sources.len()]);
        std::thread::scope(|scope| {
            let running: Vec<_> = self
                .workers
                .iter()
                .map(|worker| {
                    scope.spawn(|| -> Result<(), EngineError> {
                        while let Some(batch) = batches.get(next.fetch_add(1, Ordering::Relaxed)) {
                            let texts: Vec<&str> = batch.iter().map(|&i| sources[i]).collect();
                            let done = worker
                                .translate_batch(&texts, options, None)
                                .map_err(failed)?;
                            let mut answers = answers.lock().map_err(failed)?;
                            for (&i, (text, _)) in batch.iter().zip(done) {
                                answers[i] = text;
                            }
                        }
                        Ok(())
                    })
                })
                .collect();
            running
                .into_iter()
                .try_for_each(|r| r.join().map_err(|_| failed("a worker crashed"))?)
        })?;
        answers.into_inner().map_err(failed)
    }
}

/// The text without tags such as `<b>` or `</code2>`. OPUS would break them.
fn without_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('<') {
        out.push_str(&rest[..open]);
        let tail = &rest[open + 1..];
        let name = tail.strip_prefix('/').unwrap_or(tail);
        match name.find('>') {
            Some(end)
                if name[..end].starts_with(|c: char| c.is_ascii_lowercase())
                    && name[..end].chars().all(|c| c.is_ascii_alphanumeric()) =>
            {
                rest = &name[end + 1..];
            }
            _ => {
                out.push('<');
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out
}

impl Engine for Opus {
    fn model(&self) -> Model {
        Model::Opus
    }

    fn device(&self) -> String {
        format!("processor, {} workers", self.workers.len())
    }

    fn keeps_tags(&self) -> bool {
        false
    }

    fn batch_size(&self) -> usize {
        32
    }

    fn translate(
        &self,
        texts: &[String],
        attempt: Attempt,
    ) -> Result<Vec<Option<String>>, EngineError> {
        let clean: Vec<String> = texts.iter().map(|t| without_tags(t)).collect();
        // Lines are kept apart: a block with line breaks is a list or a table of contents.
        let plan: Vec<Vec<Vec<&str>>> = clean
            .iter()
            .map(|t| t.lines().map(sentences::split).collect())
            .collect();
        let sources: Vec<&str> = plan.iter().flatten().flatten().copied().collect();
        if sources.is_empty() {
            return Ok(vec![Some(String::new()); texts.len()]);
        }
        let options: TranslationOptions<String, String> = TranslationOptions {
            beam_size: if attempt == Attempt::First { 4 } else { 8 },
            // Repeating the same words over and over is how this model fails.
            no_repeat_ngram_size: if attempt == Attempt::First { 0 } else { 4 },
            max_decoding_length: 512,
            replace_unknowns: true,
            ..Default::default()
        };
        let mut answers = self.sentences(&sources, &options)?.into_iter();
        Ok(plan
            .iter()
            .map(|lines| assemble(lines, &mut answers))
            .collect())
    }
}

/// Put the answers for one text together again. It always takes as many answers as the text has sentences, so
/// an empty one cannot shift the texts that follow.
fn assemble(lines: &[Vec<&str>], answers: &mut impl Iterator<Item = String>) -> Option<String> {
    let mut complete = true;
    let mut out = Vec::with_capacity(lines.len());
    for line in lines {
        let mut done = Vec::with_capacity(line.len());
        for _ in line {
            let answer = answers.next().unwrap_or_default();
            complete &= !answer.trim().is_empty();
            done.push(answer.trim().to_owned());
        }
        out.push(done.join(" "));
    }
    complete.then(|| out.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::{assemble, without_tags};

    #[test]
    fn only_tags_are_removed() {
        assert_eq!(
            without_tags("the <b>red</b> and <b2>blue</b2>"),
            "the red and blue"
        );
        assert_eq!(without_tags("if a < b and c > d"), "if a < b and c > d");
        assert_eq!(without_tags("x <"), "x <");
    }

    #[test]
    fn an_empty_answer_does_not_shift_the_next_text() {
        let mut answers = ["", "b", "c", "d"].map(String::from).into_iter();
        assert_eq!(assemble(&[vec!["1", "2"]], &mut answers), None);
        assert_eq!(
            assemble(&[vec!["3"], vec!["4"]], &mut answers).as_deref(),
            Some("c\nd")
        );
    }

    /// Needs the model: set PDF_TRANSLATOR_MODELS to the models folder and run with `--ignored`.
    #[test]
    #[ignore = "needs the downloaded model"]
    fn several_workers_give_the_same_answers_as_one() {
        use super::*;
        let root = std::env::var_os("PDF_TRANSLATOR_MODELS").expect("PDF_TRANSLATOR_MODELS");
        let dir = Model::Opus.dir(Path::new(&root));
        let texts: Vec<String> = (1..=30)
            .map(|n| format!("The small house has {n} windows. It was built by hand."))
            .collect();
        let one = Opus::with_workers(&dir, 1)
            .unwrap()
            .translate(&texts, Attempt::First)
            .unwrap();
        let four = Opus::with_workers(&dir, 4)
            .unwrap()
            .translate(&texts, Attempt::First)
            .unwrap();
        assert_eq!(one, four);
        for (n, answer) in (1..=30).zip(one) {
            let answer = answer.expect("an answer");
            assert!(
                answer.contains(&n.to_string()) && answer.contains("casa"),
                "{answer}"
            );
        }
    }
}
