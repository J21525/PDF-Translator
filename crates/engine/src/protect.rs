//! Parts of a text that must come back letter for letter: links, e-mail addresses and code.

/// The links and e-mail addresses in `text`, in order.
pub fn links(text: &str) -> Vec<&str> {
    text.split(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '“' | '”' | '(' | ')'))
        .map(|word| {
            word.trim_matches(|c: char| {
                matches!(
                    c,
                    '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '’' | '[' | ']'
                )
            })
        })
        .filter(|word| is_link(word))
        .collect()
}

fn is_link(word: &str) -> bool {
    let address = word
        .split_once('@')
        .is_some_and(|(name, place)| !name.is_empty() && place.contains('.'));
    word.contains("://") || word.starts_with("www.") || address
}

/// A text whose code and links were swapped for short names that the model leaves alone.
pub struct Protected {
    pub text: String,
    originals: Vec<String>,
}

const NAME: &str = "XQ";

impl Protected {
    /// `None` when there is nothing to protect, or when the text has such names of its own.
    pub fn new(text: &str) -> Option<Self> {
        if text.contains(NAME) {
            return None;
        }
        let mut out = String::with_capacity(text.len());
        let mut originals = Vec::new();
        let mut rest = text;
        while let Some((start, end)) = code(rest) {
            swap_links(&rest[..start], &mut out, &mut originals);
            swap(&rest[start..end], &mut out, &mut originals);
            rest = &rest[end..];
        }
        swap_links(rest, &mut out, &mut originals);
        (!originals.is_empty()).then_some(Protected {
            text: out,
            originals,
        })
    }

    /// The answer with the originals back in it. `None` when the model lost or repeated one.
    pub fn restore(&self, answer: &str) -> Option<String> {
        let mut out = answer.to_owned();
        // From the last one down, so that XQ1 is not found inside XQ12.
        for (i, original) in self.originals.iter().enumerate().rev() {
            let name = format!("{NAME}{}", i + 1);
            if out.matches(&name).count() != 1 {
                return None;
            }
            out = out.replace(&name, original);
        }
        Some(out)
    }
}

fn swap(original: &str, out: &mut String, originals: &mut Vec<String>) {
    originals.push(original.to_owned());
    out.push_str(&format!("{NAME}{}", originals.len()));
}

fn swap_links(text: &str, out: &mut String, originals: &mut Vec<String>) {
    let mut rest = text;
    for link in links(text) {
        let Some(at) = rest.find(link) else { continue };
        out.push_str(&rest[..at]);
        swap(link, out, originals);
        rest = &rest[at + link.len()..];
    }
    out.push_str(rest);
}

/// Where the first `<code>…</code>` of `text` starts and ends. The tag can have a number, as in `<code2>`.
fn code(text: &str) -> Option<(usize, usize)> {
    let start = text.find("<code")?;
    let name_end = start + text[start..].find('>')?;
    let closing = format!("</{}>", &text[start + 1..name_end]);
    let end = name_end + text[name_end..].find(&closing)? + closing.len();
    Some((start, end))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_are_found_without_the_punctuation_around_them() {
        assert_eq!(
            links("See https://example.org/a?b=1, (www.test.com) or write to me@mail.org."),
            ["https://example.org/a?b=1", "www.test.com", "me@mail.org"]
        );
        assert!(links("Meet @ five. It is 2.5 or e.g. this").is_empty());
    }

    #[test]
    fn code_and_links_come_back_as_they_were() {
        let p = Protected::new("Run <code>count --all</code> or visit https://example.org now.")
            .unwrap();
        assert_eq!(p.text, "Run XQ1 or visit XQ2 now.");
        assert_eq!(
            p.restore("Visite XQ2 o ejecute XQ1.").as_deref(),
            Some("Visite https://example.org o ejecute <code>count --all</code>.")
        );
        assert_eq!(p.restore("Visite XQ2."), None);
        assert_eq!(p.restore("XQ1 XQ1 XQ2"), None);
    }

    #[test]
    fn more_than_nine_are_not_mixed_up() {
        let text: Vec<String> = (1..=12).map(|n| format!("www.site{n}.org")).collect();
        let text = text.join(" and ");
        let p = Protected::new(&text).unwrap();
        assert_eq!(p.restore(&p.text).as_deref(), Some(text.as_str()));
    }

    #[test]
    fn ordinary_text_is_left_alone() {
        assert!(Protected::new("Nothing <b>special</b> here").is_none());
        assert!(Protected::new("The XQ1 engine, www.example.org").is_none());
    }
}
