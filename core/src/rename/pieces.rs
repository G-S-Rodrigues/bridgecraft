//! A pattern as the parts of a new name, and back.
use crate::words::t;
use crate::tr;
use std::collections::HashMap;
use std::path::PathBuf;

/// A part of a new name. `Number(None)` is `{n}`, without a width.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Piece { Text(String), Name, Number(Option<usize>), /** The name that the file had before it was renamed. */ Original }

/// A pattern, and the original names kept in the files, if someone looked.
#[derive(Clone, Default)]
pub struct Naming { pub pattern: String, pub originals: Option<HashMap<PathBuf, String>> }
impl From<&str> for Naming { fn from(pattern: &str) -> Naming { Naming { pattern: pattern.into(), originals: None } } }

/// The parts of `pattern`: none if it is empty.
pub fn pieces(pattern: &str) -> Result<Vec<Piece>, String> {
    let (mut all, mut rest) = (vec![], pattern);
    while let Some(open) = rest.find('{') {
        if open > 0 { all.push(Piece::Text(rest[..open].into())) }
        let close = rest[open..].find('}').ok_or(t("an opening brace has no closing one"))? + open;
        all.push(match &rest[open + 1..close] {
            "name" => Piece::Name,
            "n" => Piece::Number(None),
            "original" => Piece::Original,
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
        Piece::Original => "{original}".into(),
        Piece::Number(None) => "{n}".into(),
        Piece::Number(Some(width)) => format!("{{n:{width}}}"),
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::{plan, plan_named, Step};
    use std::path::PathBuf;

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
            ("{original}", vec![Piece::Original]),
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

    /// The new name of `file`, whose stored original name is `stored`.
    fn given_back(file: &str, stored: &str) -> Result<String, String> {
        let d = tempfile::tempdir().unwrap();
        let from = d.path().join(file);
        let how = Naming { pattern: "{original}".into(), originals: Some([(from.clone(), stored.to_string())].into()) };
        let steps = plan_named(&[from], &how, 1, false)?;
        Ok(steps[0].to.file_name().unwrap().to_string_lossy().into_owned())
    }

    #[test]
    fn an_original_name_loses_its_ending_once() {
        for (stored, file, want) in [
            ("APM04275.ARW", "0007.ARW", "APM04275.ARW"),
            ("APM04275.ARW", "0007.jpg", "APM04275.jpg"),
            ("APM04275", "0007.jpg", "APM04275.jpg"),
            ("Rome.2024", "0007.jpg", "Rome.2024.jpg"),
            ("a.b.JPG", "0007.jpg", "a.b.jpg"),
            // The stored text goes in as it is.
            ("a{n}.jpg", "0007.jpg", "a{n}.jpg"),
        ] { assert_eq!(given_back(file, stored), Ok(want.into()), "{stored} on {file}") }
        // Nothing stored can lead anywhere else.
        for stored in ["..\\x.jpg", "a/b.jpg", ".x.jpg"] { assert!(given_back("0007.jpg", stored).is_err_and(|e| e.contains("can't be used")), "{stored}") }
    }

    #[test]
    fn a_plan_with_original_names() {
        let d = tempfile::tempdir().unwrap();
        let [a, b, c] = ["1.jpg", "2.jpg", "3.jpg"].map(|n| d.path().join(n));
        let how = |pattern: &str, named: &[(&PathBuf, &str)]| Naming { pattern: pattern.into(), originals: Some(named.iter().map(|(p, n)| ((*p).clone(), n.to_string())).collect()) };
        let names = |steps: Vec<Step>| steps.iter().map(|s| s.to.file_name().unwrap().to_string_lossy().into_owned()).collect::<Vec<_>>();
        let two = [(&a, "x.jpg"), (&b, "y.jpg")];
        let all = [a.clone(), b.clone(), c.clone()];
        assert_eq!(plan_named(&all, &how("{original}", &two), 1, false).map(names), Ok(vec!["x.jpg".to_string(), "y.jpg".into(), "3.jpg".into()]));
        let same = [(&a, "x.jpg"), (&b, "x.JPG")];
        assert_eq!(plan_named(&all, &how("{original}", &same), 1, false), Err("two files would be named x.jpg".into()));
        assert_eq!(plan_named(&all, &how("{original}_{n}", &same), 1, false).map(names), Ok(vec!["x_1.jpg".to_string(), "x_2.jpg".into(), "3_3.jpg".into()]));
        assert_eq!(plan(&all, "{original}", 1), Err("unknown token {original}".into()));
        // A RAW that gets its name written gets an `.xmp`, which the other RAW would share.
        let (raw, other) = (d.path().join("a.cr3"), d.path().join("b.dng"));
        for p in [&raw, &other] { std::fs::write(p, "a RAW photo").unwrap() }
        let how = how("{original}", &[(&raw, "b.cr3")]);
        assert!(plan_named(std::slice::from_ref(&raw), &how, 1, false).is_ok());
        assert!(plan_named(std::slice::from_ref(&raw), &how, 1, true).is_err_and(|e| e.contains("share its tags")));
    }
}

