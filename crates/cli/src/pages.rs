//! Page lists such as `1-5,8`.

/// Pages counted from 1.
#[derive(Debug, Clone, PartialEq)]
pub struct Pages(pub Vec<usize>);

/// More than any PDF has. It keeps a slip such as 1-99999999999 from filling the memory.
const LAST: usize = 100_000;

pub fn parse(text: &str) -> Result<Pages, String> {
    let number = |s: &str| {
        s.trim()
            .parse::<usize>()
            .ok()
            .filter(|n| (1..=LAST).contains(n))
            .ok_or_else(|| {
                format!(
                    "\"{}\" is not a page number. Write pages like 1-5,8",
                    s.trim()
                )
            })
    };
    let mut pages = Vec::new();
    for part in text.split(',') {
        match part.split_once('-') {
            None => pages.push(number(part)?),
            Some((first, last)) => {
                let (first, last) = (number(first)?, number(last)?);
                if first > last {
                    return Err(format!(
                        "{first}-{last} goes backwards. Write {last}-{first}"
                    ));
                }
                pages.extend(first..=last);
            }
        }
    }
    Ok(Pages(pages))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_and_ranges_are_understood() {
        assert_eq!(parse("3"), Ok(Pages(vec![3])));
        assert_eq!(parse("1-3, 8"), Ok(Pages(vec![1, 2, 3, 8])));
    }

    #[test]
    fn mistakes_are_explained() {
        for text in ["", "0", "a", "1-", "-3", "2,,3", "1-99999999999"] {
            assert!(parse(text).unwrap_err().contains("1-5,8"), "{text}");
        }
        assert!(parse("5-2").unwrap_err().contains("2-5"));
    }
}
