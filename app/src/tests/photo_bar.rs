//! The row of small photos below the large one, the number of the photo, and the line under it.
use super::*;
use crate::lang;

/// A photo that is cheap to decode and to enlarge.
fn strip(p: &Path) { image::RgbImage::from_fn(360, 4, |x, _| image::Rgb([x as u8, 90, 90])).save(p).unwrap() }

/// The window on a folder with these files. A name that ends in `/` is a folder.
fn desk(files: &[&str], size: egui::Vec2) -> (Scratch, Screen, Bridge) {
    let home = scratch();
    let dir = home.join("in");
    fs::create_dir(&dir).unwrap();
    for n in files {
        let p = dir.join(n);
        match Path::new(n).extension().and_then(|e| e.to_str()) {
            _ if n.ends_with('/') => fs::create_dir(p).unwrap(),
            Some("png" | "jpg") => strip(&p),
            _ => fs::write(p, "words").unwrap(),
        }
    }
    let s = Screen::new(size);
    let mut b = open(&s.ctx, &dir, &home);
    settle_files(&mut b);
    s.rest(&mut b);
    (home, s, b)
}

fn index(b: &Bridge, name: &str) -> usize { names(b).iter().position(|n| *n == name).expect("the file is there") }
fn pick(b: &mut Bridge, name: &str) { let i = index(b, name); b.act(Act::Pick(i)) }
/// Whether this text is on screen, once things are at rest.
fn shows(s: &Screen, b: &mut Bridge, text: &str) -> bool { s.rest(b).iter().any(|t| t.text == text) }
/// Whether there is any number of a photo on screen.
fn numbered(s: &Screen, b: &mut Bridge) -> bool { s.rest(b).iter().any(|t| t.text.contains(" of ")) }

#[test]
fn the_number_is_always_there() {
    let (_home, s, mut b) = desk(&["a.png", "b.png", "c.png", "notes.txt"], vec2(1360.0, 860.0));
    pick(&mut b, "a.png");
    b.act(Act::Review(true));
    assert!(shows(&s, &mut b, "1 of 3"));
    b.act(Act::Step(1));
    assert!(shows(&s, &mut b, "2 of 3"));
    pick(&mut b, "notes.txt");
    assert!(!numbered(&s, &mut b), "a text file has no number");

    for name in ["a.png", "b.png"] {
        pick(&mut b, name);
        b.act(Act::Tag(Edit::Rating(5)));
    }
    settle_files(&mut b);
    b.files.filter.toggle(Facet::Rating, "5");
    b.files.refilter();
    pick(&mut b, "a.png");
    assert!(shows(&s, &mut b, "1 of 2"), "the hidden one isn't counted");

    b.act(Act::Review(false));
    b.act(Act::View(View::Filmstrip));
    pick(&mut b, "b.png");
    assert!(shows(&s, &mut b, "2 of 2"), "in the Filmstrip view");

    b.files.filter.toggle(Facet::Rating, "5");
    b.files.refilter();
    let like = b.files.entries.iter().find(|e| e.name == "a.png").unwrap().clone();
    let many = (0..1234).map(|i| {
        let name = format!("{i:04}.png");
        bridgecraft_core::entry::Entry { path: like.path.with_file_name(&name), name, ..like.clone() }
    }).collect();
    b.files.replace(many);
    b.act(Act::Pick(1233));
    b.act(Act::Review(true));
    assert!(shows(&s, &mut b, "1\u{a0}234 of 1\u{a0}234"));
}

/// The pieces of text in the line under the large photo.
fn line_of(s: &Screen, b: &mut Bridge) -> Vec<Text> {
    let low = s.size.y - 40.0;
    s.rest(b).into_iter().filter(|t| t.at.center().y > low).collect()
}

#[test]
fn nothing_overlaps_in_the_line_below() {
    let name = format!("{}.png", "a-long-name-".repeat(5));
    for size in [vec2(820.0, 520.0), vec2(1360.0, 860.0)] {
        let (_home, s, mut b) = desk(&[name.as_str()], size);
        pick(&mut b, &name);
        b.act(Act::Tag(Edit::Rating(5)));
        b.act(Act::Tag(Edit::Label("Red".into())));
        settle_files(&mut b);
        b.act(Act::Review(true));
        for message in ["", "something went wrong with a file, and this says at some length what it was and why"] {
            for l in lang::ALL {
                lang::set(l);
                b.message = message.into();
                let line = line_of(&s, &mut b);
                let which = format!("{} at {} wide, message {}", l.code, size.x, !message.is_empty());
                let whole = |what: &str| {
                    let t = line.iter().find(|t| t.text == what).unwrap_or_else(|| panic!("{which}: no {what}"));
                    assert!(t.clip.expand(0.5).contains_rect(t.at) && t.at.min.x >= 0.0 && t.at.max.x <= size.x, "{which}: {what} is cut");
                };
                whole(&crate::tr!("{at} of {all}", at = 1, all = 1));
                whole(lang::t("Close"));
                for (i, one) in line.iter().enumerate() {
                    for other in &line[i + 1..] {
                        let both = one.at.intersect(one.clip).intersect(other.at.intersect(other.clip));
                        assert!(both.width() <= 0.5 || both.height() <= 0.5, "{which}: {} overlaps {}", one.text, other.text);
                    }
                }
                let hint = crate::review::hint();
                let first = hint.split("   ").next().unwrap();
                let shown = line.iter().find(|t| t.text.starts_with(first));
                if let Some(t) = shown {
                    assert!(hint.strip_prefix(&t.text).is_some_and(|rest| rest.is_empty() || rest.starts_with("   ")), "{which}: half a part in {}", t.text);
                }
                if l.code == "en" && size.x > 1000.0 && message.is_empty() {
                    assert_eq!(shown.map(|t| t.text.as_str()), Some(hint), "all of it fits");
                }
            }
        }
        lang::set(&lang::ALL[0]);
    }
}
