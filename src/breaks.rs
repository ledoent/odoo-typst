//! Where a line may break inside a word.
//!
//! The old WebKit has a table of its own for this, which is not what Unicode says and
//! Typst does: `short-term` may break after the hyphen, also before a digit, but a date
//! or a path never after its slash. Measured on wkhtmltopdf for every pair of ASCII
//! characters.

/// Whether a line may end after `c` when `next` follows.
fn allowed(c: char, next: char) -> bool {
    match c {
        // Odoo puts a no-break mark between a minus sign and its number.
        '-' => next.is_ascii() || next.is_alphanumeric(),
        '?' => !"!\"'),./:;?]}".contains(next),
        _ if "!\"#%&)*+,.:;=>\\]|}~".contains(c) && "(<[{".contains(next) => true,
        '–' => !next.is_ascii_digit(),
        '—' | '…' | '\u{200b}' => true,
        _ => next == '—' || next == '\u{200b}' || is_cjk(c) || is_cjk(next),
    }
}

fn is_cjk(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{ac00}'..='\u{d7a3}' | '\u{f900}'..='\u{faff}')
}

/// The parts of a word that stay in one piece.
pub fn pieces(word: &str) -> impl Iterator<Item = &str> {
    let mut rest = word;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let pairs = rest.char_indices().zip(rest.chars().skip(1));
        let mut cuts = pairs.filter(|((_, c), next)| allowed(*c, *next));
        let end = cuts.next().map_or(rest.len(), |((at, c), _)| at + c.len_utf8());
        let (piece, tail) = rest.split_at(end);
        rest = tail;
        Some(piece)
    })
}

/// Whether a letter belongs to a script written from right to left. `None` for the rest,
/// such as digits, which go by what is around them.
pub fn right_to_left(c: char) -> Option<bool> {
    let turned = matches!(c, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}');
    c.is_alphabetic().then_some(turned)
}

/// Whether Typst, left alone, breaks this word at the same places.
pub fn is_plain(word: &str) -> bool {
    word.chars().zip(word.chars().skip(1)).all(|(c, next)| match c {
        '-' => next.is_ascii_alphabetic() || !allowed(c, next),
        // Typst may break after these, and anywhere in what looks like a link.
        '/' | '!' | '}' | '|' | '?' => false,
        _ => !(next.is_ascii() && allowed(c, next)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cut(word: &str) -> String {
        pieces(word).collect::<Vec<_>>().join("|")
    }

    #[test]
    fn words_break_where_wkhtmltopdf_breaks_them() {
        assert_eq!(cut("short-term-rental"), "short-|term-|rental");
        assert_eq!(cut("BK-FC/2026/0023"), "BK-|FC/2026/0023");
        assert_eq!(cut("2026-12-26"), "2026-|12-|26");
        assert_eq!(cut("12/26/2026"), "12/26/2026");
        assert_eq!(cut("https://a.bc/de-fg?h=i&j=k"), "https://a.bc/de-|fg?|h=i&j=k");
        assert_eq!(cut("(a)(b)"), "(a)|(b)");
        assert_eq!(cut("f(x)[0]"), "f(x)|[0]");
        assert_eq!(cut("quotes@example.com"), "quotes@example.com");
        assert_eq!(cut("why?!"), "why?!");
        assert_eq!(cut("a—b–c–2"), "a|—|b–|c–2");
        assert_eq!(cut("日本a"), "日|本|a");
        assert_eq!(cut("-"), "-");
        assert_eq!(cut("-\u{feff}4.20"), "-\u{feff}4.20");
        assert_eq!(cut(""), "");
    }

    #[test]
    fn only_words_typst_breaks_differently_are_special() {
        for word in ["plain", "well-known", "5%", "a@b.com", "1,234.50", "why?", "and/", "–", "$"] {
            assert!(is_plain(word), "{word}");
        }
        for word in ["2026-12", "and/or", "https://x", "a?b", "f.(x)"] {
            assert!(!is_plain(word), "{word}");
        }
    }
}
