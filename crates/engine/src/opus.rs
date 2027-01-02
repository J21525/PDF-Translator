//! OPUS-MT small on the processor, through CTranslate2.

use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{RecvTimeoutError, channel};

use ct2rs::tokenizers::sentencepiece::Tokenizer;
use ct2rs::{ComputeType, Config, TranslationOptions, Translator};

use crate::protect::Protected;
use crate::sentences;
use crate::{Attempt, Engine, EngineError, LOOK, Model, Watch};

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

    /// The translations of `sources`, in order. What was not done when `watch` said stop is empty.
    fn sentences(
        &self,
        sources: &[&str],
        options: &TranslationOptions<String, String>,
        watch: Watch<'_>,
    ) -> Result<Vec<String>, EngineError> {
        // Sentences of the same length go together, the longest first, so that no worker waits for another.
        let mut order: Vec<usize> = (0..sources.len()).collect();
        order.sort_by_key(|&i| std::cmp::Reverse(sources[i].len()));
        let batches: Vec<&[usize]> = order.chunks(BATCH).collect();
        let next = AtomicUsize::new(0);
        let answers = Mutex::new(vec![String::new(); sources.len()]);
        let stop = AtomicBool::new(!watch(0.0));
        let whole: usize = sources.iter().map(|s| s.len()).sum();
        let (finished, news) = channel();
        std::thread::scope(|scope| {
            let running: Vec<_> = self
                .workers
                .iter()
                .map(|worker| {
                    let finished = finished.clone();
                    let (batches, next, answers, stop) = (&batches, &next, &answers, &stop);
                    scope.spawn(move || -> Result<(), EngineError> {
                        while !stop.load(Ordering::Relaxed)
                            && let Some(batch) = batches.get(next.fetch_add(1, Ordering::Relaxed))
                        {
                            let texts: Vec<&str> = batch.iter().map(|&i| sources[i]).collect();
                            let done = worker
                                .translate_batch(&texts, options, None)
                                .map_err(failed)?;
                            let mut answers = answers.lock().map_err(failed)?;
                            for (&i, (text, _)) in batch.iter().zip(done) {
                                answers[i] = text;
                            }
                            let _ = finished.send(texts.iter().map(|t| t.len()).sum::<usize>());
                        }
                        Ok(())
                    })
                })
                .collect();
            // The channel closes when the last worker is done.
            drop(finished);
            let mut done = 0;
            loop {
                match news.recv_timeout(LOOK) {
                    Ok(length) => done += length,
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                }
                if !watch(done as f32 / whole.max(1) as f32) {
                    stop.store(true, Ordering::Relaxed);
                }
            }
            running
                .into_iter()
                .try_for_each(|r| r.join().map_err(|_| failed("a worker crashed"))?)
        })?;
        answers.into_inner().map_err(failed)
    }

    /// Translate texts that have no tags.
    fn plain(
        &self,
        texts: &[String],
        options: &TranslationOptions<String, String>,
        watch: Watch<'_>,
    ) -> Result<Vec<Option<String>>, EngineError> {
        // Lines are kept apart: a block with line breaks is a list or a table of contents.
        let plan: Vec<Vec<Vec<&str>>> = texts
            .iter()
            .map(|t| t.lines().map(sentences::split).collect())
            .collect();
        let sources: Vec<&str> = plan.iter().flatten().flatten().copied().collect();
        if sources.is_empty() {
            return Ok(vec![Some(String::new()); texts.len()]);
        }
        let mut answers = self.sentences(&sources, options, watch)?.into_iter();
        Ok(plan
            .iter()
            .map(|lines| assemble(lines, &mut answers))
            .collect())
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
        watch: Watch<'_>,
    ) -> Result<Vec<Option<String>>, EngineError> {
        let options: TranslationOptions<String, String> = TranslationOptions {
            beam_size: if attempt == Attempt::First { 4 } else { 8 },
            // Repeating the same words over and over is how this model fails.
            no_repeat_ngram_size: if attempt == Attempt::First { 0 } else { 4 },
            max_decoding_length: 512,
            replace_unknowns: true,
            ..Default::default()
        };
        // OPUS would translate commands and web addresses, so it gets short names in their place.
        let protected: Vec<Option<Protected>> = texts.iter().map(|t| Protected::new(t)).collect();
        let clean: Vec<String> = texts
            .iter()
            .zip(&protected)
            .map(|(t, p)| without_tags(p.as_ref().map_or(t, |p| &p.text)))
            .collect();
        let mut answers = self.plain(&clean, &options, watch)?;
        let mut lost = Vec::new();
        for (i, p) in protected.iter().enumerate() {
            let Some(p) = p else { continue };
            answers[i] = answers[i].take().and_then(|a| p.restore(&a));
            if answers[i].is_none() {
                lost.push(i);
            }
        }
        // Where a name did not come back, the text itself is better than nothing.
        if !lost.is_empty() {
            let again: Vec<String> = lost.iter().map(|&i| without_tags(&texts[i])).collect();
            let second = self.plain(&again, &options, &mut |_| watch(1.0))?;
            for (i, answer) in lost.into_iter().zip(second) {
                answers[i] = answer;
            }
        }
        Ok(answers)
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

    /// Needs the model: see below.
    #[test]
    #[ignore = "needs the downloaded model"]
    fn commands_and_links_are_not_translated() {
        use super::*;
        let root = std::env::var_os("PDF_TRANSLATOR_MODELS").expect("PDF_TRANSLATOR_MODELS");
        let opus = Opus::load(&Model::Opus.dir(Path::new(&root))).unwrap();
        let text = "Run <code>count --all seeds.csv</code> to check the <b>numbers</b>, or visit https://example.org for more details.";
        let answer = opus
            .translate(&[text.to_string()], Attempt::First, &mut |_| true)
            .unwrap()
            .remove(0)
            .unwrap();
        assert!(
            answer.contains("<code>count --all seeds.csv</code>"),
            "{answer}"
        );
        assert!(answer.contains("https://example.org"), "{answer}");
        assert!(!answer.contains("<b>"), "{answer}");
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
            .translate(&texts, Attempt::First, &mut |_| true)
            .unwrap();
        let four = Opus::with_workers(&dir, 4)
            .unwrap()
            .translate(&texts, Attempt::First, &mut |_| true)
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
