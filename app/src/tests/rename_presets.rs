//! Saved rows of the rename window, under a name, as Bridge's presets. Never the number.
use super::*;
use eframe::egui::{Key, KeyboardShortcut, Modifiers};

const HINT: &str = "Name of the preset";
const BOX: &str = "Keep the original name in the photo";

fn all_read(b: &mut Bridge) { until(b, "all read", |b| b.is_all_read() && b.tagger.pending == 0 && !b.files.waits_for_dates()) }

/// The rename window, open on all photos of `d`.
fn window(s: &Screen, d: &Path, home: &Path, pattern: &str) -> Bridge {
    let mut b = open(&s.ctx, d, home);
    ask(&mut b, pattern);
    b
}
fn ask(b: &mut Bridge, pattern: &str) {
    all_read(b);
    b.act(Act::SelectAll);
    b.act(Act::Ask(Dialog::Rename));
    b.forms.rename.pattern = pattern.into();
}
fn setup(names: &[&str]) -> (Scratch, Scratch, Screen) {
    let (d, home) = (scratch(), scratch());
    for n in names { picture(&d.join(n)) }
    (d, home, Screen::new(vec2(1360.0, 860.0)))
}
fn says(s: &Screen, b: &mut Bridge, text: &str) -> bool { s.rest(b).iter().any(|t| t.text == text) }
fn type_in(s: &Screen, b: &mut Bridge, words: &str) {
    s.rest(b);
    s.frame(b, vec![egui::Event::Text(words.into())]);
    s.rest(b);
}
/// Saves what is in the window under `name`, with the button.
fn save_as(s: &Screen, b: &mut Bridge, name: &str) {
    s.click_text(b, "Save…");
    s.rest(b);
    // The line has the chosen preset's name in it, which the new one takes the place of.
    s.press(b, KeyboardShortcut::new(Modifiers::COMMAND, Key::A));
    type_in(s, b, name);
    s.click_text(b, "Save");
    s.rest(b);
}
fn saved<'a>(b: &'a Bridge, name: &str) -> Option<(&'a str, bool)> { b.library.presets.get(name).map(|p| (p.pattern.as_str(), p.keep)) }

#[test]
fn a_preset_is_saved_chosen_and_replaced() {
    let (d, home, s) = setup(&["a.jpg"]);
    let mut b = window(&s, &d, &home, "Rome_{n:4}");
    s.click_text(&mut b, BOX);
    assert!(b.forms.rename.keep);
    save_as(&s, &mut b, "Work");
    assert!(says(&s, &mut b, "Work") && saved(&b, "Work") == Some(("Rome_{n:4}", true)), "{:?}", b.library.presets);
    s.click_text(&mut b, "4 digits");
    s.click_text(&mut b, "3 digits");
    assert!(says(&s, &mut b, "Work (changed)"));
    s.click_text(&mut b, BOX);
    assert!(!b.forms.rename.keep);
    s.click_text(&mut b, "Work (changed)");
    s.click_text(&mut b, "Work");
    assert_eq!((b.forms.rename.pattern.as_str(), b.forms.rename.keep), ("Rome_{n:4}", true));
    for words in ["Work", "4 digits", "a.jpg  to  Rome_0001.jpg"] { assert!(says(&s, &mut b, words), "{words}") }
    b.forms.rename.pattern = "Sea_{n:4}".into();
    s.rest(&mut b);
    s.click_text(&mut b, "Save…");
    assert!(says(&s, &mut b, "Work") && says(&s, &mut b, "Replace"), "the line has the chosen name");
    s.click_text(&mut b, "Replace");
    assert_eq!(saved(&b, "Work"), Some(("Sea_{n:4}", true)));
    assert_eq!(b.library.presets.len(), 1);
    drop(b);
    let mut b = window(&s, &d, &home, "Sea_{n:4}");
    b.forms.rename.keep = true;
    assert!(says(&s, &mut b, "Work"), "after a restart it shows the name of what is there");
    b.forms.rename.pattern = "other".into();
    s.click_text(&mut b, "No preset");
    assert!(says(&s, &mut b, "Work"), "and the list has it");
}

#[test]
fn a_preset_brings_no_number() {
    let (d, home, s) = setup(&["a.jpg", "b.jpg"]);
    let mut b = window(&s, &d, &home, "{n}");
    b.forms.rename.start = 7;
    s.click_text(&mut b, "Save…");
    type_in(&s, &mut b, "Work");
    s.press(&mut b, KeyboardShortcut::new(Modifiers::NONE, Key::Enter));
    s.rest(&mut b);
    assert_eq!(saved(&b, "Work"), Some(("{n}", false)));
    s.click_text(&mut b, "Rename 2 files");
    until(&mut b, "renamed", |b| !b.moving.is_busy());
    let choose = |b: &mut Bridge, s: &Screen| {
        ask(b, "x{n}");
        s.click_text(b, "Work (changed)");
        s.click_text(b, "Work");
        s.rest(b);
    };
    choose(&mut b, &s);
    assert_eq!((b.forms.rename.start, b.forms.rename.pattern.as_str()), (9, "{n}"));
    drop(b);
    let mut b = window(&s, &d, &home, "x{n}");
    s.click_text(&mut b, "No preset");
    s.click_text(&mut b, "Work");
    assert_eq!(b.forms.rename.start, 9, "after a restart");
    b.forms.rename.start = 500;
    choose(&mut b, &s);
    assert_eq!(b.forms.rename.start, 500);
}

#[test]
fn a_preset_is_deleted_with_a_second_click() {
    let (d, home, s) = setup(&["a.jpg"]);
    let mut b = window(&s, &d, &home, "{n}");
    // Without a preset there is nothing to delete.
    s.click_text(&mut b, "Delete…");
    assert!(!s.rest(&mut b).iter().any(|t| t.text.starts_with("Delete ") && t.text != "Delete…"));
    save_as(&s, &mut b, "Work");
    s.click_text(&mut b, "Delete…");
    assert!(saved(&b, "Work").is_some(), "one click deletes nothing");
    s.click_text(&mut b, "Delete Work");
    assert_eq!((saved(&b, "Work"), b.forms.rename.pattern.as_str()), (None, "{n}"));
    assert!(says(&s, &mut b, "No preset"));
    drop(b);
    let b = window(&s, &d, &home, "{n}");
    assert!(b.library.presets.is_empty(), "gone after a restart");
}

#[test]
fn presets_of_other_versions_and_a_damaged_library() {
    let (d, home, s) = setup(&["a.jpg"]);
    let file = home.join("config/library.json");
    fs::create_dir_all(home.join("config")).unwrap();
    fs::write(&file, r#"{"presets": {"Later": {"pattern": "{date}", "keep": false}}}"#).unwrap();
    let mut b = window(&s, &d, &home, "{n}");
    s.click_text(&mut b, "No preset");
    s.click_text(&mut b, "Later");
    assert!(says(&s, &mut b, "unknown token {date}") && !says(&s, &mut b, "Rename 1 file"));
    assert_eq!(saved(&b, "Later"), Some(("{date}", false)));
    // Nothing that can be read is nothing to save.
    for nothing in ["", "{oops}"] {
        b.forms.rename.pattern = nothing.into();
        s.rest(&mut b);
        s.click_text(&mut b, "Save…");
        assert!(!says(&s, &mut b, HINT), "{nothing}");
    }
    b.forms.rename.pattern = "{n}".into();
    s.rest(&mut b);
    save_as(&s, &mut b, "   ");
    assert_eq!(b.library.presets.len(), 1, "a name of spaces saves nothing");
    drop(b);
    // A damaged library is never written over, and a preset lasts as long as the window.
    fs::write(&file, "nonsense").unwrap();
    let mut b = window(&s, &d, &home, "{n:4}");
    save_as(&s, &mut b, "Work");
    b.forms.rename.pattern = "x".into();
    s.rest(&mut b);
    s.click_text(&mut b, "Work (changed)");
    s.click_text(&mut b, "Work");
    assert_eq!(b.forms.rename.pattern, "{n:4}");
    drop(b);
    assert_eq!(fs::read_to_string(&file).unwrap(), "nonsense");
}

#[test]
fn a_second_click_on_save_closes_the_line_for_the_name() {
    let (d, home, s) = setup(&["a.jpg"]);
    let mut b = window(&s, &d, &home, "Rome_{n:4}");
    s.click_text(&mut b, "Save…");
    assert!(says(&s, &mut b, "Save") && !says(&s, &mut b, "No preset"));
    s.click_text(&mut b, "Save…");
    assert!(says(&s, &mut b, "No preset") && !says(&s, &mut b, "Save"));
    assert!(b.forms.dialog == Dialog::Rename && b.library.presets.is_empty());
}
