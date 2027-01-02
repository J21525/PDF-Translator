//! Having the model translate text blocks, and checking what comes back.

use celsus_core::inline::without_tags;
use celsus_core::layout::short_leaders;
use celsus_core::translate::{Problem, check, strip_source_glosses};
use pdf_translator_engine::protect::links;
use pdf_translator_engine::{Attempt, Engine, EngineError, Watch};

/// The translation of every text, in order; `None` where the model gave nothing usable. An answer that fails a
/// check, such as a number that got lost, is asked for once more and the better of the two is taken. When
/// `watch` stops the work, only answers that passed are given.
pub fn translate(
    engine: &dyn Engine,
    texts: &[String],
    watch: Watch<'_>,
) -> Result<Vec<Option<String>>, EngineError> {
    let mut stopped = false;
    let mut look = |part: f32| {
        stopped |= !watch(part);
        !stopped
    };
    // A contents entry can end in a hundred dots, which models like to continue for ever.
    let asked: Vec<String> = texts.iter().map(|t| short_leaders(t)).collect();
    let mut best = answers(engine, &asked, Attempt::First, &mut look)?;
    let again: Vec<usize> = (0..asked.len())
        .filter(|&i| problems(engine, &asked[i], best[i].as_deref()) > 0)
        .collect();
    if !again.is_empty() && look(1.0) {
        let retry: Vec<String> = again.iter().map(|&i| asked[i].clone()).collect();
        let second = answers(engine, &retry, Attempt::Again, &mut |_| look(1.0))?;
        for (i, answer) in again.into_iter().zip(second) {
            if problems(engine, &asked[i], answer.as_deref())
                < problems(engine, &asked[i], best[i].as_deref())
            {
                best[i] = answer;
            }
        }
    }
    if stopped {
        for (source, answer) in asked.iter().zip(&mut best) {
            if problems(engine, source, answer.as_deref()) > 0 {
                *answer = None;
            }
        }
    }
    Ok(best)
}

fn answers(
    engine: &dyn Engine,
    asked: &[String],
    attempt: Attempt,
    watch: Watch<'_>,
) -> Result<Vec<Option<String>>, EngineError> {
    if asked.is_empty() {
        return Ok(Vec::new());
    }
    let answers = engine.translate(asked, attempt, watch)?;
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

/// Whether a translation that was taken still fails a check, so that the user should look at it.
pub fn is_doubtful(engine: &dyn Engine, text: &str, answer: &str) -> bool {
    problems(engine, &short_leaders(text), Some(answer)) > 0
}

/// How much is wrong with an answer. None at all is worse than any other.
fn problems(engine: &dyn Engine, source: &str, answer: Option<&str>) -> usize {
    let Some(answer) = answer else {
        return usize::MAX;
    };
    let lost_links = links(source)
        .into_iter()
        .filter(|link| !answer.contains(link))
        .count();
    let others = check(source, answer)
        .iter()
        // A model that cannot keep bold and italics will not do so the second time either.
        .filter(|p| engine.keeps_tags() || !matches!(p, Problem::Tags))
        .count();
    lost_links + others + usize::from(loses_a_negation(source, answer))
}

const NO_ENGLISH: &[&str] = &[
    "not", "no", "never", "none", "nor", "neither", "without", "cannot", "nothing", "nobody",
];
const NO_SPANISH: &[&str] = &[
    "no", "ni", "nunca", "jamás", "sin", "nada", "nadie", "ningún", "ninguna", "ninguno", "tampoco",
];

/// Whether far fewer words say "no" than in the source: "do not include" must not become "incluyen". The two
/// languages do not always use the same number of them, so a small difference is no mistake.
fn loses_a_negation(source: &str, answer: &str) -> bool {
    let count = |text: &str, words: &[&str]| {
        without_tags(text)
            .to_lowercase()
            .replace('’', "'")
            .split(|c: char| !c.is_alphabetic() && c != '\'')
            .filter(|w| words.contains(w) || (w.ends_with("n't") && words == NO_ENGLISH))
            .count()
    };
    count(source, NO_ENGLISH) > count(answer, NO_SPANISH) * 2
}

#[cfg(test)]
mod tests {
    use super::loses_a_negation;

    #[test]
    fn a_lost_not_is_noticed() {
        let source = "Prices are in euros and do not include taxes.";
        assert!(loses_a_negation(
            source,
            "Los precios son en euros e incluyen impuestos."
        ));
        assert!(!loses_a_negation(
            source,
            "Los precios no incluyen impuestos."
        ));
        assert!(loses_a_negation("You don’t need it", "Lo necesita"));
        assert!(!loses_a_negation("It is never cold", "Nunca hace frío"));
        assert!(!loses_a_negation(
            "A note about notes",
            "Una nota sobre notas"
        ));
    }
}
