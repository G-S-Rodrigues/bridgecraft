//! The rename window with one row for each part of the new name.
use super::*;
use crate::lang::{self, t, tn};
use crate::tr;
use bridgecraft_core::library::Preset;
use eframe::egui::{Key, KeyboardShortcut, Modifiers};

const MINUS: &str = "−";

fn on_disk(d: &Path) -> Vec<String> {
    let mut all: Vec<String> = fs::read_dir(d).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    all.sort();
    all
}
fn all_read(b: &mut Bridge) { until(b, "all read", |b| b.is_all_read() && b.tagger.pending == 0 && !b.files.waits_for_dates()) }

/// The window, open on these photos, all selected.
fn desk(size: egui::Vec2, photos: &[String], pattern: &str) -> (Scratch, Scratch, Screen, Bridge) {
    let (d, home) = (scratch(), scratch());
    for n in photos { picture(&d.join(n)) }
    let s = Screen::new(size);
    let mut b = open(&s.ctx, &d, &home);
    all_read(&mut b);
    b.act(Act::SelectAll);
    b.act(Act::Ask(Dialog::Rename));
    b.forms.rename.pattern = pattern.into();
    (d, home, s, b)
}
fn named(names: &[&str]) -> Vec<String> { names.iter().map(|n| (*n).to_owned()).collect() }

fn says(s: &Screen, b: &mut Bridge, text: &str) -> bool { s.rest(b).iter().any(|t| t.text == text) }
/// Where each of these words is, from the top down.
fn places(s: &Screen, b: &mut Bridge, text: &str) -> Vec<egui::Pos2> {
    let mut all: Vec<_> = s.rest(b).iter().filter(|t| t.text == text).map(|t| t.at.center()).collect();
    all.sort_by(|a, b| a.y.total_cmp(&b.y));
    all
}
fn click_last(s: &Screen, b: &mut Bridge, text: &str) {
    let at = *places(s, b, text).last().unwrap_or_else(|| panic!("{text} is not on screen"));
    s.click(b, at);
}
fn type_in(s: &Screen, b: &mut Bridge, words: &str) {
    s.frame(b, vec![egui::Event::Text(words.into())]);
    s.rest(b);
}

#[test]
fn a_number_from_seven_with_four_digits() {
    let (d, _home, s, mut b) = desk(vec2(1360.0, 860.0), &named(&["a.jpg", "b.jpg"]), "");
    s.click_text(&mut b, "Text");
    s.click_text(&mut b, "Sequence number");
    let row = places(&s, &mut b, "Sequence number")[0];
    let start = s.rest(&mut b).iter().find(|t| t.text == "1" && (t.at.center().y - row.y).abs() < 4.0).expect("the start field").at.center();
    s.click(&mut b, start);
    type_in(&s, &mut b, "7");
    s.press(&mut b, KeyboardShortcut::new(Modifiers::NONE, Key::Enter));
    s.click_text(&mut b, "3 digits");
    s.click_text(&mut b, "4 digits");
    assert!(says(&s, &mut b, "a.jpg  to  0007.jpg"), "{}", b.forms.rename.pattern);
    s.click_text(&mut b, "Rename 2 files");
    assert_eq!(on_disk(&d), ["0007.jpg", "0008.jpg"], "{}", b.message);
    assert_eq!(b.forms.rename.start, 9);
}

#[test]
fn plus_adds_a_row_and_minus_takes_it_away() {
    let (_d, _home, s, mut b) = desk(vec2(1360.0, 860.0), &named(&["a.jpg"]), "{name}");
    s.click_text(&mut b, "+");
    s.click_text(&mut b, "Text to add");
    type_in(&s, &mut b, "Rome");
    assert!(says(&s, &mut b, "a.jpg  to  aRome.jpg"), "{}", b.forms.rename.pattern);
    click_last(&s, &mut b, "Text");
    click_last(&s, &mut b, "Current name");
    assert!(says(&s, &mut b, "a.jpg  to  aa.jpg"), "{}", b.forms.rename.pattern);
    click_last(&s, &mut b, "Current name");
    click_last(&s, &mut b, "Text");
    assert!(says(&s, &mut b, "a.jpg  to  a.jpg"), "{}", b.forms.rename.pattern);
    assert_eq!(places(&s, &mut b, MINUS).len(), 2);
    click_last(&s, &mut b, MINUS);
    assert_eq!((places(&s, &mut b, MINUS).len(), b.forms.rename.pattern.as_str()), (1, "{name}"));
    click_last(&s, &mut b, MINUS);
    assert_eq!((places(&s, &mut b, MINUS).len(), b.forms.rename.pattern.as_str()), (1, "{name}"), "the last row stays");
}

#[test]
fn a_remembered_name_is_shown_in_rows() {
    let (_d, _home, s, mut b) = desk(vec2(1360.0, 860.0), &named(&["a.jpg"]), "");
    for (pattern, shown) in [
        ("trip {n:4}", &["Text", "trip ", "Sequence number", "4 digits"][..]),
        ("half typed", &["Text", "half typed"]),
        ("{oops}", &["Text", "{oops}", "unknown token {oops}"]),
        ("{n:9}", &["Sequence number", "9 digits"]),
    ] {
        b.forms.rename.pattern = pattern.into();
        for _ in 0..3 { s.rest(&mut b); }
        for words in shown { assert!(says(&s, &mut b, words), "{pattern}: {words}") }
        assert_eq!(b.forms.rename.pattern, pattern);
    }
}

/// The words of the window itself: those painted after its frame.
fn window_words(s: &Screen, b: &mut Bridge) -> (Rect, Vec<Text>) {
    s.rest(b);
    let id = egui::Id::unique(("dialog", std::mem::discriminant(&Dialog::Rename)));
    let window = s.ctx.memory(|m| m.area_rect(id)).expect("the window");
    let shapes = s.shapes(b, vec![]);
    fn is_frame(shape: &egui::Shape, window: Rect) -> bool {
        match shape {
            egui::Shape::Rect(r) => (r.rect.min - window.min).length() < 2.0 && (r.rect.max - window.max).length() < 2.0,
            egui::Shape::Vec(all) => all.iter().any(|inner| is_frame(inner, window)),
            _ => false,
        }
    }
    let frame = shapes.iter().rposition(|c| is_frame(&c.shape, window)).expect("its frame");
    let mut found = vec![];
    fn take(shape: &egui::Shape, clip: Rect, found: &mut Vec<Text>) {
        match shape {
            egui::Shape::Text(t) => found.push(Text { text: t.galley.text().into(), at: t.galley.rect.translate(t.pos.to_vec2()), clip, cut: t.galley.elided }),
            egui::Shape::Vec(all) => for inner in all { take(inner, clip, found) },
            _ => {}
        }
    }
    for c in &shapes[frame..] { take(&c.shape, c.clip_rect, &mut found) }
    (window, found)
}
/// The clickable things of the window, without those that are as large as a part of it.
fn controls(s: &Screen) -> Vec<Rect> {
    s.ctx.viewport(|v| v.prev_pass.widgets.layers().filter(|(l, _)| l.order == egui::Order::Middle)
        .flat_map(|(_, w)| w.iter().filter(|w| w.sense.senses_click()).map(|w| w.interact_rect)).filter(|r| r.is_positive() && r.height() < 60.0).collect())
}

/// No two controls over each other.
fn apart(s: &Screen, case: &str) {
    let clickable = controls(s);
    for (i, a) in clickable.iter().enumerate() {
        for c in &clickable[i + 1..] {
            let both = a.intersect(*c);
            assert!(both.width() < 1.0 || both.height() < 1.0, "{case}: {a:?} is over {c:?}");
        }
    }
}

const EIGHT: &str = "{n:4}a{name}b{n:4}c{name}d";

/// Every word is whole and inside the window, and the window inside the screen, in all languages.
fn fits(size: egui::Vec2, zoom: f32, languages: &[lang::Language]) {
    let photos: Vec<String> = (0..12).map(|i| format!("p{i:02}.jpg")).collect();
    let (_d, _home, s, mut b) = desk(size / zoom, &photos, "{n:4}");
    s.ctx.set_zoom_factor(zoom);
    let screen = Rect::from_min_size(pos2(0.0, 0.0), size / zoom);
    let whole = |w: &Text| !w.cut && w.clip.expand(0.5).contains_rect(w.at) && screen.expand(0.5).contains_rect(w.at);
    let low = size.y < 600.0;
    b.library.presets.insert("Work".into(), Preset { pattern: "{n:4}".into(), keep: false });
    for l in languages {
        lang::set(l);
        crate::fonts::use_brought(&s.ctx, l.code);
        s.rest(&mut b);
        let letter = match l.code { "ja" => Some('あ'), "ko" => Some('한'), "zh" => Some('们'), "th" => Some('ก'), "lo" => Some('ກ'), _ => None };
        if let Some(c) = letter { assert!(s.ctx.fonts_mut(|f| f.has_glyph(&egui::FontId::proportional(14.0), c)), "{}: its letters are measured", l.code) }
        for (pattern, rows, first) in [("{n:4}", 1, "0001"), ("{n:4}_Rome_{name}", 3, "0001_Rome_p00"), (EIGHT, 8, "")] {
            let case = format!("{} {rows} rows {size:?} {zoom}", l.code);
            b.forms.rename.pattern = pattern.into();
            let (window, words) = window_words(&s, &mut b);
            let at = |want: &str| -> Option<&Text> { words.iter().filter(|w| w.text == want).find(|w| whole(w)) };
            let mut wanted = vec![tn("Rename {n} file", "Rename {n} files", 12), t("Cancel").to_owned()];
            // With everything larger, as with eight rows, only the buttons have to be in sight.
            let all = rows < 8 && zoom == 1.0;
            if all {
                assert!(screen.expand(0.5).contains_rect(window), "{case}: {window:?}");
                wanted.extend([t("Presets"), t("Save…"), t("Delete…"), t("New names"), t("Sequence number"), t("Keep the original name in the photo")].map(str::to_owned));
                wanted.push(if rows == 1 { "Work".to_owned() } else { t("No preset").to_owned() });
                wanted.push(tn("{n} digit", "{n} digits", 4));
                wanted.push(tr!("{from}  to  {to}", from = "p00.jpg", to = format_args!("{first}.jpg")));
                if rows == 3 { wanted.extend([t("Text"), t("Current name")].map(str::to_owned)) }
                // Below these, a low window scrolls once there are more rows.
                if rows == 1 || !low {
                    wanted.extend([t("Options"), t("Preview"), t("Every photo is written again first, which can take minutes. A name kept earlier stays. Files that aren't photos don't keep theirs.")].map(str::to_owned));
                    wanted.push(tn("and {n} more", "and {n} more", 4));
                    for w in words.iter() { assert!(whole(w), "{case}: \"{}\" is cut or out of sight, {:?} in {:?}", w.text, w.at, w.clip) }
                }
            }
            for want in &wanted { assert!(at(want).is_some(), "{case}: \"{want}\" is missing or cut") }
            // Plus and minus go by what can be clicked too.
            let clickable = controls(&s);
            for sign in ["+", MINUS] {
                let signs: Vec<_> = words.iter().filter(|w| w.text == sign && whole(w)).collect();
                if all { assert_eq!(signs.len(), rows, "{case}: {sign}") }
                for w in signs { assert!(clickable.iter().any(|r| r.contains(w.at.center()) && screen.contains_rect(*r)), "{case}: {sign} can't be clicked") }
            }
            apart(&s, &case);
        }
        if zoom == 1.0 { presets_fit(&s, &mut b, l.code, &whole) }
    }
    lang::set(&lang::ALL[0]);
}

/// The line for a name, and a name too long to show, beside a list and two buttons.
fn presets_fit(s: &Screen, b: &mut Bridge, code: &str, whole: &dyn Fn(&Text) -> bool) {
    let buttons = |words: &[Text]| [t("Save…"), t("Delete…")].map(|w| words.iter().find(|x| x.text == w && whole(x)).unwrap_or_else(|| panic!("{code}: \"{w}\" is missing or cut")).at);
    b.forms.rename.pattern = "{n:4}".into();
    let short = buttons(&window_words(s, b).1);
    // The line for a name, which takes the list's place.
    b.forms.rename.naming = Some("Work".into());
    let words = window_words(s, b).1;
    buttons(&words);
    for want in [t("Replace"), "Work"] { assert!(words.iter().any(|x| x.text == want && whole(x)), "{code}: \"{want}\" is missing or cut") }
    apart(s, code);
    b.forms.rename.naming = None;
    let long = "W".repeat(60);
    let kept = std::mem::replace(&mut b.library.presets, [(long.clone(), Preset { pattern: "{n:4}".into(), keep: false })].into());
    let moved = buttons(&window_words(s, b).1);
    assert!(short.iter().zip(moved).all(|(a, c)| (a.min - c.min).length() < 1.0), "{code}: a long name moved something, {short:?} {moved:?}");
    apart(s, code);
    b.library.presets = kept;
}

// Each draws the window many times in each language, so the languages are shared between tests.
const HALF: usize = 8;

#[test]
fn the_rename_window_fits_a_small_window() { fits(vec2(820.0, 520.0), 1.0, &lang::ALL[..HALF]) }

#[test]
fn the_rename_window_fits_a_small_window_in_the_other_languages() { fits(vec2(820.0, 520.0), 1.0, &lang::ALL[HALF..]) }

#[test]
fn the_rename_window_fits_a_small_window_with_everything_larger() { fits(vec2(820.0, 520.0), 1.2, lang::ALL) }

#[test]
fn the_rename_window_fits_a_large_window() { fits(vec2(1360.0, 860.0), 1.0, &lang::ALL[..HALF]) }

#[test]
fn the_rename_window_fits_a_large_window_in_the_other_languages() { fits(vec2(1360.0, 860.0), 1.0, &lang::ALL[HALF..]) }
