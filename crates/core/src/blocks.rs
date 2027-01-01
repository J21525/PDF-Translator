//! Having the model translate text blocks, and checking what comes back.

use celsus_core::layout::short_leaders;
use celsus_core::translate::{Problem, check, strip_source_glosses};
use pdf_translator_engine::{Attempt, Engine, EngineError};

/// The translation of every text, in order; `None` where the model gave nothing usable. An answer that fails a
/// check, such as a number that got lost, is asked for once more and the better of the two is taken.
pub fn translate(
    engine: &dyn Engine,
    texts: &[String],
) -> Result<Vec<Option<String>>, EngineError> {
    // A contents entry can end in a hundred dots, which models like to continue for ever.
    let asked: Vec<String> = texts.iter().map(|t| short_leaders(t)).collect();
    let mut best = answers(engine, &asked, Attempt::First)?;
    let again: Vec<usize> = (0..asked.len())
        .filter(|&i| problems(engine, &asked[i], best[i].as_deref()) > 0)
        .collect();
    if !again.is_empty() {
        let retry: Vec<String> = again.iter().map(|&i| asked[i].clone()).collect();
        let second = answers(engine, &retry, Attempt::Again)?;
        for (i, answer) in again.into_iter().zip(second) {
            if problems(engine, &asked[i], answer.as_deref())
                < problems(engine, &asked[i], best[i].as_deref())
            {
                best[i] = answer;
            }
        }
    }
    Ok(best)
}

fn answers(
    engine: &dyn Engine,
    asked: &[String],
    attempt: Attempt,
) -> Result<Vec<Option<String>>, EngineError> {
    if asked.is_empty() {
        return Ok(Vec::new());
    }
    let answers = engine.translate(asked, attempt)?;
    if answers.len() != asked.len() {
        return Err(EngineError::Failed(format!(
            "it gave {} answers for {} texts",
            answers.len(),
            asked.len()
        )));
    }
    Ok(asked
        .iter()
        .zip(answers)
        .map(|(source, answer)| answer.map(|a| strip_source_glosses(source, &a)))
        .collect())
}

/// How much is wrong with an answer. None at all is worse than any other.
fn problems(engine: &dyn Engine, source: &str, answer: Option<&str>) -> usize {
    let Some(answer) = answer else {
        return usize::MAX;
    };
    check(source, answer)
        .iter()
        // A model that cannot keep bold and italics will not do so the second time either.
        .filter(|p| engine.keeps_tags() || !matches!(p, Problem::Tags))
        .count()
}
