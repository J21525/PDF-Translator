//! Cutting a paragraph into sentences. OPUS was trained on single sentences and drops text when it gets more.

/// Words that end in a full stop without ending a sentence.
const ABBREVIATIONS: &[&str] = &[
    "mr", "mrs", "ms", "dr", "prof", "st", "sr", "jr", "vs", "etc", "e.g", "i.e", "cf", "al",
    "fig", "figs", "eq", "eqs", "no", "nos", "vol", "vols", "ch", "sec", "pp", "p", "ed", "eds",
    "inc", "ltd", "co", "corp", "approx", "dept", "est", "gen", "gov", "rev", "jan", "feb", "mar",
    "apr", "jun", "jul", "aug", "sep", "sept", "oct", "nov", "dec", "u.s", "u.k", "a.m", "p.m",
    "ph.d", "b.c", "a.d",
];

/// The longest piece handed to the model, in characters. Longer sentences are cut at a comma or a space.
const LONGEST: usize = 600;

/// The sentences of `text`, in order and without the spaces between them.
pub fn split(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut i = 0;
    while i < chars.len() {
        if !matches!(chars[i].1, '.' | '!' | '?' | '…') {
            i += 1;
            continue;
        }
        let stop = chars[i].0;
        // Take "?!", "...", and closing quotes or brackets along.
        let mut end = i + 1;
        while end < chars.len()
            && matches!(
                chars[end].1,
                '.' | '!' | '?' | '…' | '"' | '\'' | '”' | '’' | ')' | ']' | '»'
            )
        {
            end += 1;
        }
        let mut next = end;
        while next < chars.len() && chars[next].1.is_whitespace() {
            next += 1;
        }
        let ends = next > end
            && next < chars.len()
            && begins_sentence(chars[next].1)
            && !(chars[i].1 == '.' && end == i + 1 && is_abbreviation(&text[start..stop]));
        if ends {
            push(&text[start..chars[end].0], &mut out);
            start = chars[next].0;
        }
        i = end;
    }
    push(&text[start..], &mut out);
    out
}

fn begins_sentence(c: char) -> bool {
    c.is_uppercase()
        || c.is_ascii_digit()
        || matches!(c, '"' | '\'' | '“' | '‘' | '(' | '[' | '«' | '—')
}

fn is_abbreviation(before: &str) -> bool {
    let word = before
        .rsplit(|c: char| c.is_whitespace() || matches!(c, '(' | '[' | '"' | '“'))
        .next()
        .unwrap_or("");
    // A single capital is an initial, as in "J. Smith". "I" is a word.
    let mut letters = word.chars();
    if let (Some(c), None) = (letters.next(), letters.next())
        && c.is_uppercase()
        && c != 'I'
    {
        return true;
    }
    ABBREVIATIONS.contains(&word.to_lowercase().as_str())
}

fn push<'t>(mut piece: &'t str, out: &mut Vec<&'t str>) {
    piece = piece.trim();
    while piece.len() > LONGEST {
        let mut limit = LONGEST;
        while !piece.is_char_boundary(limit) {
            limit -= 1;
        }
        let head = &piece[..limit];
        let cut = head
            .rfind([',', ';', ':'])
            .filter(|&c| c > limit / 3)
            .map(|c| c + 1)
            .or_else(|| head.rfind(' '))
            .unwrap_or(limit);
        if cut == 0 {
            break;
        }
        out.push(piece[..cut].trim());
        piece = piece[cut..].trim();
    }
    if !piece.is_empty() {
        out.push(piece);
    }
}

#[cfg(test)]
mod tests {
    use super::split;

    #[test]
    fn sentences_are_separated() {
        assert_eq!(
            split("One. Two! Three? Four"),
            ["One.", "Two!", "Three?", "Four"]
        );
        assert_eq!(
            split("\"Stop!\" she said. He did."),
            ["\"Stop!\" she said.", "He did."]
        );
        assert_eq!(
            split("Wait... What? (Yes.) No."),
            ["Wait...", "What?", "(Yes.)", "No."]
        );
        assert!(split("  ").is_empty());
    }

    #[test]
    fn abbreviations_numbers_and_initials_stay_together() {
        for text in [
            "Dr. Smith met J. R. Brown at 5 p.m. Monday.",
            "It grew 12.5% (see Fig. 3) in version 2.4.1 of the tool.",
            "Use a browser, e.g. Firefox, and visit example.org today.",
        ] {
            assert_eq!(split(text), [text]);
        }
    }

    #[test]
    fn nothing_is_lost_from_very_long_sentences() {
        let text = "a long list of words, ".repeat(100);
        let pieces = split(&text);
        assert!(pieces.len() > 1 && pieces.iter().all(|p| p.len() <= 600));
        assert_eq!(pieces.join(" "), text.trim());
        // No place to cut, and letters of more than one byte.
        let solid = "é".repeat(900);
        assert_eq!(split(&solid).concat(), solid);
    }
}
