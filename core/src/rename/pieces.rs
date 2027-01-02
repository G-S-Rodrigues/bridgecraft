//! A pattern as the parts of a new name, and back.
use crate::words::t;
use crate::tr;

/// A part of a new name. `Number(None)` is `{n}`, without a width.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Piece { Text(String), Name, Number(Option<usize>) }

/// The parts of `pattern`: none if it is empty.
pub fn pieces(pattern: &str) -> Result<Vec<Piece>, String> {
    let (mut all, mut rest) = (vec![], pattern);
    while let Some(open) = rest.find('{') {
        if open > 0 { all.push(Piece::Text(rest[..open].into())) }
        let close = rest[open..].find('}').ok_or(t("an opening brace has no closing one"))? + open;
        all.push(match &rest[open + 1..close] {
            "name" => Piece::Name,
            "n" => Piece::Number(None),
            token => {
                let width = token.strip_prefix("n:").and_then(|w| w.parse::<usize>().ok()).filter(|w| *w <= 12);
                Piece::Number(Some(width.ok_or_else(|| tr!("unknown token {token}", token = format_args!("{{{token}}}")))?))
            }
        });
        rest = &rest[close + 1..];
    }
    if !rest.is_empty() { all.push(Piece::Text(rest.into())) }
    Ok(all)
}

/// The pattern that these parts are written as.
pub fn text(all: &[Piece]) -> String {
    all.iter().map(|p| match p {
        Piece::Text(s) => s.clone(),
        Piece::Name => "{name}".into(),
        Piece::Number(None) => "{n}".into(),
        Piece::Number(Some(width)) => format!("{{n:{width}}}"),
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pattern_is_read_into_pieces_and_back() {
        use Piece::{Name, Number, Text};
        let said = |s: &str| Text(s.into());
        for (pattern, want) in [
            ("{name}_{n:3}", vec![Name, said("_"), Number(Some(3))]),
            ("{n:4}", vec![Number(Some(4))]),
            ("{n}", vec![Number(None)]),
            ("trip {n} of {name}", vec![said("trip "), Number(None), said(" of "), Name]),
            ("a}b", vec![said("a}b")]),
            ("", vec![]),
        ] {
            let read = pieces(pattern).unwrap();
            assert_eq!(read, want, "{pattern}");
            assert_eq!(text(&read), pattern);
        }
        assert_eq!(pieces("{n"), Err("an opening brace has no closing one".into()));
        assert_eq!(pieces("{oops}"), Err("unknown token {oops}".into()));
        assert_eq!(pieces("{n:13}"), Err("unknown token {n:13}".into()));
        // Read today as 4, and written as that: the text changes, the number doesn't.
        for other in ["{n:04}", "{n:+4}"] { assert_eq!(text(&pieces(other).unwrap()), "{n:4}") }
    }
}
