//! Paragraphs that go on in the next column or on the next page. The PDF has them as separate blocks, and half a
//! sentence cannot be translated well. So the pieces are put together for the model, and its answer is cut up
//! again to fill the same places. The same is done with a label that is broken over two lines of a table cell.

use celsus_core::layout::{SOFT_HYPHEN, TextBlock, join_lines};

/// A block of the PDF and the page it is on.
pub struct Found {
    pub page: usize,
    pub block: TextBlock,
}

/// What the model gets as one text.
#[derive(Debug, PartialEq)]
pub struct Paragraph {
    pub text: String,
    /// The page and the text of every piece: one, or more if it goes on somewhere else.
    pub parts: Vec<(usize, String)>,
    /// The lines of a label that was broken to fit in. Empty for everything else.
    pub lines: Vec<(usize, String)>,
}

impl Paragraph {
    /// The translation of each part. `None` when the answer is too short to be shared out.
    pub fn share(&self, answer: &str) -> Option<Vec<String>> {
        if self.parts.len() > 1 {
            return cut(answer, &self.parts);
        }
        let lines = match self.lines.as_slice() {
            [] => None,
            lines => cut(answer, lines),
        };
        Some(vec![
            lines.map_or_else(|| answer.to_owned(), |l| l.join("\n")),
        ])
    }
}

/// Single lines that may stand between two pieces, such as page headers.
const BETWEEN: usize = 4;
/// Shorter pieces are labels or table cells rather than paragraphs, in characters.
const SHORTEST: usize = 30;

/// Group the blocks, which are in reading order.
pub fn group(found: &[Found]) -> Vec<Paragraph> {
    let mut used = vec![false; found.len()];
    let mut out = Vec::new();
    for first in 0..found.len() {
        if used[first] {
            continue;
        }
        let mut last = first;
        let mut text = found[first].block.source();
        let mut parts = vec![(found[first].page, text.clone())];
        while let Some(next) = continuation(found, &used, last) {
            used[next] = true;
            let source = found[next].block.source();
            text = join(&found[last].block, &text, &source);
            parts.push((found[next].page, source));
            last = next;
        }
        let lines = broken_label(&text);
        if !lines.is_empty() {
            text = join_lines(lines.iter().map(|(_, l)| l.as_str()));
        }
        out.push(Paragraph { text, parts, lines });
    }
    out
}

/// The lines of `source` if they are one text, such as "Ground" and "floor" in a narrow table cell. Separate
/// entries begin with capitals or numbers.
fn broken_label(source: &str) -> Vec<(usize, String)> {
    let lines: Vec<&str> = source.lines().collect();
    let goes_on = |l: &&str| l.starts_with(|c: char| c.is_lowercase() || c == '(');
    if lines.len() < 2 || !lines[1..].iter().all(goes_on) {
        return Vec::new();
    }
    lines.into_iter().map(|l| (0, l.to_owned())).collect()
}

fn continuation(found: &[Found], used: &[bool], from: usize) -> Option<usize> {
    if !stops_in_the_middle(&found[from].block) {
        return None;
    }
    for (i, next) in found.iter().enumerate().skip(from + 1).take(BETWEEN + 1) {
        if !used[i] && goes_on(&found[from], next) {
            return Some(i);
        }
        if next.block.lines.len() > 1 {
            return None;
        }
    }
    None
}

fn stops_in_the_middle(block: &TextBlock) -> bool {
    let text = block.plain();
    !block.keeps_lines()
        && text.chars().count() >= SHORTEST
        && text
            .trim_end()
            .ends_with(|c: char| c.is_alphanumeric() || matches!(c, ',' | '-'))
}

fn goes_on(a: &Found, b: &Found) -> bool {
    let (x, y) = (&a.block.style, &b.block.style);
    let same_look = (x.font_size - y.font_size).abs() < 0.3
        && (x.bold, x.italic, x.monospace, x.serif) == (y.bold, y.italic, y.monospace, y.serif);
    let next_place = if a.page == b.page {
        // The next column: to the right, and starting higher than the first piece ends.
        b.block.rect.x0 > a.block.rect.x1 - 2.0 && b.block.rect.y0 < a.block.rect.y1
    } else {
        b.page == a.page + 1
    };
    same_look
        && next_place
        && !b.block.keeps_lines()
        && b.block.plain().starts_with(|c: char| c.is_lowercase())
}

fn join(last: &TextBlock, text: &str, next: &str) -> String {
    // A word that was cut in two: "culti-" and "vated".
    let cut = last
        .lines
        .last()
        .is_some_and(|l| l.text.trim_end().ends_with(SOFT_HYPHEN));
    if cut {
        format!("{text}{next}")
    } else {
        join_lines([text, next])
    }
}

/// Cut a translation into as many pieces as `parts` has, each about as long as its part was. It is cut between
/// words and never inside a pair of tags. `None` when there are not enough places to cut.
pub fn cut(translation: &str, parts: &[(usize, String)]) -> Option<Vec<String>> {
    let length = |text: &str| text.chars().count() as f32;
    let whole: f32 = parts.iter().map(|(_, p)| length(p)).sum();
    let mut out = Vec::with_capacity(parts.len());
    let mut rest = translation.trim();
    let mut left = whole;
    for (_, part) in &parts[..parts.len().saturating_sub(1)] {
        let target = length(rest) * length(part) / left;
        let slack = length(rest) * 0.15;
        let at = places(rest)
            .map(|at| {
                let off = (length(&rest[..at]) - target).abs();
                // Words in italics or bold belong in the piece that had them.
                let wrong = tags(&rest[..at]) != tags(part);
                (at, off + if wrong { slack } else { 0.0 })
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))?
            .0;
        out.push(rest[..at].trim_end().to_owned());
        rest = rest[at..].trim_start();
        left -= length(part);
    }
    out.push(rest.to_owned());
    out.iter().all(|p| !p.is_empty()).then_some(out)
}

/// The spaces outside tags, as byte positions.
fn places(text: &str) -> impl Iterator<Item = usize> {
    let mut inside = false;
    text.char_indices().filter_map(move |(i, c)| {
        if c == '<' {
            let tail = &text[i + 1..];
            if tail.starts_with('/') {
                inside = false;
            } else if is_tag(tail) {
                inside = true;
            }
        }
        (c == ' ' && !inside && i > 0).then_some(i)
    })
}

fn is_tag(after_bracket: &str) -> bool {
    after_bracket.find('>').is_some_and(|end| {
        end > 0
            && after_bracket[..end]
                .chars()
                .all(|c| c.is_ascii_alphanumeric())
    })
}

fn tags(text: &str) -> usize {
    text.match_indices('<')
        .filter(|(i, _)| is_tag(&text[i + 1..]))
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(texts: &[&str]) -> Vec<(usize, String)> {
        texts.iter().map(|t| (1, t.to_string())).collect()
    }

    #[test]
    fn a_translation_is_cut_between_words_in_proportion() {
        let pieces = cut(
            "Nuestras plantas cultivadas más antiguas, como el trigo",
            &parts(&["Our oldest", "cultivated plants, such as wheat"]),
        )
        .unwrap();
        assert_eq!(pieces.len(), 2);
        assert!(pieces[0].len() < pieces[1].len());
        assert_eq!(
            pieces.join(" "),
            "Nuestras plantas cultivadas más antiguas, como el trigo"
        );
    }

    #[test]
    fn tags_are_never_cut_and_stay_with_their_piece() {
        let pieces = cut(
            "uno dos tres <i>cuatro cinco seis</i> siete ocho",
            &parts(&["one two three <i>four five six</i>", "seven eight"]),
        )
        .unwrap();
        assert_eq!(pieces[0], "uno dos tres <i>cuatro cinco seis</i>");
        assert_eq!(pieces[1], "siete ocho");
        assert!(cut("<b>uno dos</b>", &parts(&["one", "two"])).is_none());
    }

    #[test]
    fn a_label_in_a_narrow_cell_is_one_text() {
        let lines = broken_label("Ground\nfloor");
        assert_eq!(lines.len(), 2);
        let label = Paragraph {
            text: "Ground floor".into(),
            parts: parts(&["Ground\nfloor"]),
            lines,
        };
        assert_eq!(label.share("Planta baja").unwrap(), ["Planta\nbaja"]);
        assert_eq!(label.share("Abajo").unwrap(), ["Abajo"]);
        assert!(broken_label("Apples\nPears").is_empty());
        assert!(broken_label("one line").is_empty());
    }

    #[test]
    fn three_pieces_get_three_answers() {
        let pieces = cut("a b c d e f", &parts(&["a b", "c d", "e f"])).unwrap();
        assert_eq!(pieces, ["a b", "c d", "e f"]);
        assert!(cut("solo", &parts(&["a", "b"])).is_none());
    }
}
