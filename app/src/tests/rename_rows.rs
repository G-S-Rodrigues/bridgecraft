//! The rename window with one row for each part of the new name.
use super::*;
use crate::lang::{self, t, tn};
use crate::renaming::{name_all, tests::PLANS};
use crate::tr;
use bridgecraft_core::library::Preset;
use bridgecraft_core::xmp::Change;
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
    // Enough for the window to take its size. All of `rest` would take these tests over their time.
    for _ in 0..2 { s.frame(b, vec![]); }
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
        for (pattern, rows, first) in [("{n:4}", 1, "0001"), ("{n:4}_Rome_{name}", 3, "0001_Rome_p00"), ("{n:4}_Rome_{original}", 3, "0001_Rome_p00"), (EIGHT, 8, "")] {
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
                let third = if pattern.contains("original") { t("Original name") } else { t("Current name") };
                if rows == 3 { wanted.extend([t("Text"), third].map(str::to_owned)) }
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

// Each draws the window many times in each language, so the languages are shared between tests,
// a quarter or a half to each.
fn quarter(n: usize) -> &'static [lang::Language] { &lang::ALL[4 * n..if n == 3 { lang::ALL.len() } else { 4 * n + 4 }] }

#[test]
fn the_rename_window_fits_a_small_window_in_the_first_languages() { fits(vec2(820.0, 520.0), 1.0, quarter(0)) }

#[test]
fn the_rename_window_fits_a_small_window_in_the_second_languages() { fits(vec2(820.0, 520.0), 1.0, quarter(1)) }

#[test]
fn the_rename_window_fits_a_small_window_in_the_third_languages() { fits(vec2(820.0, 520.0), 1.0, quarter(2)) }

#[test]
fn the_rename_window_fits_a_small_window_in_the_fourth_languages() { fits(vec2(820.0, 520.0), 1.0, quarter(3)) }

#[test]
fn the_rename_window_fits_a_large_window_in_the_first_languages() { fits(vec2(1360.0, 860.0), 1.0, quarter(0)) }

#[test]
fn the_rename_window_fits_a_large_window_in_the_second_languages() { fits(vec2(1360.0, 860.0), 1.0, quarter(1)) }

#[test]
fn the_rename_window_fits_a_large_window_in_the_third_languages() { fits(vec2(1360.0, 860.0), 1.0, quarter(2)) }

#[test]
fn the_rename_window_fits_a_large_window_in_the_fourth_languages() { fits(vec2(1360.0, 860.0), 1.0, quarter(3)) }

#[test]
fn the_rename_window_fits_a_small_window_with_everything_larger_in_the_first_languages() { fits(vec2(820.0, 520.0), 1.2, &lang::ALL[..8]) }

#[test]
fn the_rename_window_fits_a_small_window_with_everything_larger_in_the_other_languages() { fits(vec2(820.0, 520.0), 1.2, &lang::ALL[8..]) }

const AGAIN: &str = "Files are being read again. Try again in a moment, or refresh if it stays so";
const ALREADY: &str = "These files have this name already";

/// A JPG that holds its original name as Bridge writes it: an attribute.
fn as_bridge_keeps(p: &Path, width: u32, stored: &str) {
    image::RgbImage::new(width, 16).save(p).unwrap();
    let xmp = as_xmp(stored);
    let body = [b"http://ns.adobe.com/xap/1.0/\0".as_slice(), xmp.as_bytes()].concat();
    let mut bytes = fs::read(p).unwrap();
    let length = u16::try_from(body.len() + 2).unwrap().to_be_bytes();
    bytes.splice(2..2, [[0xFF, 0xE1].as_slice(), &length, &body].concat());
    fs::write(p, bytes).unwrap();
}
fn as_xmp(stored: &str) -> String {
    format!(r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:xmpMM="http://ns.adobe.com/xap/1.0/mm/" xmpMM:PreservedFileName="{stored}"/></rdf:RDF></x:xmpmeta>"#)
}
/// All that is shown, read, and again after what BridgeCraft changed.
fn read_again(b: &mut Bridge) { until(b, "read again", |b| b.is_all_read() && b.tagger.pending == 0 && !b.files.owes_dates() && b.files.outdated.is_empty()) }
fn press(b: &mut Bridge) {
    b.act(Act::Rename);
    until(b, "renamed or refused", |b| !b.moving.is_busy());
}
fn kept(d: &Path, n: &str) -> Option<String> { meta::original_name(&d.join(n)).unwrap() }

/// The rename window on all that is in `d`.
fn rename_window(d: &Path, home: &Path, pattern: &str) -> (Screen, Bridge) {
    let s = Screen::new(vec2(1360.0, 860.0));
    let mut b = open(&s.ctx, d, home);
    read_again(&mut b);
    b.act(Act::SelectAll);
    b.act(Act::Ask(Dialog::Rename));
    b.forms.rename.pattern = pattern.into();
    (s, b)
}

#[test]
fn photos_get_their_original_names_back() {
    let (d, home) = (scratch(), scratch());
    picture(&d.join("a.jpg"));
    fs::write(d.join("b.arw"), "a RAW photo").unwrap();
    meta::write(&d.join("b.arw"), &Change { rating: Some(4), ..Default::default() }).unwrap();
    as_bridge_keeps(&d.join("c.jpg"), 24, "CAM9.JPG");
    let (s, mut b) = rename_window(&d, &home, "{n}");
    b.forms.rename.keep = true;
    press(&mut b);
    read_again(&mut b);
    assert_eq!(on_disk(&d), ["1.jpg", "2.arw", "2.xmp", "3.jpg"], "{}", b.message);
    b.act(Act::SelectAll);
    b.act(Act::Ask(Dialog::Rename));
    (b.forms.rename.pattern, b.forms.rename.keep) = (String::new(), false);
    s.click_text(&mut b, "Text");
    s.click_text(&mut b, "Original name");
    s.click_text(&mut b, "Rename 3 files");
    assert_eq!(on_disk(&d), ["CAM9.jpg", "a.jpg", "b.arw", "b.xmp"], "{}", b.message);
    read_again(&mut b);
    assert_eq!(b.files.tags_of(&d.join("b.arw")).rating, 4);
    assert_eq!([kept(&d, "a.jpg"), kept(&d, "b.arw"), kept(&d, "CAM9.jpg")], ["a.jpg", "b.arw", "CAM9.JPG"].map(|n| Some(n.to_owned())));
    b.act(Act::UndoRename);
    assert_eq!(on_disk(&d), ["1.jpg", "2.arw", "2.xmp", "3.jpg"], "{}", b.message);
}

#[test]
fn files_without_an_original_name_are_said_and_stay() {
    let (d, home) = (scratch(), scratch());
    as_bridge_keeps(&d.join("a.jpg"), 24, "CAM1.JPG");
    picture(&d.join("b.jpg"));
    fs::write(d.join("v.mp4"), "a video").unwrap();
    let (s, mut b) = rename_window(&d, &home, "{original}");
    let said = "No original name was found for 2 files. Their current name is used";
    assert!(says(&s, &mut b, said) && says(&s, &mut b, "Rename 1 file"));
    s.click_text(&mut b, "Rename 1 file");
    assert_eq!((b.message.as_str(), on_disk(&d)), ("Renamed 1 file", vec!["CAM1.jpg".to_owned(), "b.jpg".into(), "v.mp4".into()]));
    read_again(&mut b);
    b.act(Act::UndoRename);
    assert_eq!(b.message, "Restored 1 file");
    read_again(&mut b);
    // None with one: nothing to rename, and no empty rename takes the place of the last one.
    fs::remove_file(d.join("a.jpg")).unwrap();
    b.act(Act::Refresh);
    until(&mut b, "listed", |b| b.files.entries.len() == 2);
    read_again(&mut b);
    b.act(Act::SelectAll);
    b.act(Act::Ask(Dialog::Rename));
    b.forms.rename.pattern = "{original}".into();
    assert!(says(&s, &mut b, said) && says(&s, &mut b, ALREADY) && !s.rest(&mut b).iter().any(|t| t.text.starts_with("Rename 0") || t.text == "Rename 2 files"));
    b.message.clear();
    b.act(Act::Rename);
    assert_eq!(b.message, ALREADY);
}

#[test]
fn an_original_name_waits_for_the_new_reading() {
    let (d, home) = (scratch(), scratch());
    as_bridge_keeps(&d.join("a.jpg"), 24, "CAM1.JPG");
    let (s, mut b) = rename_window(&d, &home, "{original}");
    // Read again, with no answer that counts until the test says so.
    let paths: Vec<PathBuf> = b.files.entries.iter().map(|e| e.path.clone()).collect();
    b.files.await_dates(paths.clone(), u64::MAX);
    b.act(Act::Rename);
    assert_eq!((b.message.as_str(), on_disk(&d)), (AGAIN, vec!["a.jpg".to_owned()]));
    assert!(says(&s, &mut b, AGAIN) && !says(&s, &mut b, "Rename 1 file"));
    for p in &paths { let f = bridgecraft_core::facts::read(p); b.files.take_facts(p.clone(), u64::MAX, f); }
    press(&mut b);
    assert_eq!(on_disk(&d), ["CAM1.jpg"], "{}", b.message);
    // A number alone doesn't wait.
    read_again(&mut b);
    b.act(Act::SelectAll);
    b.forms.rename.pattern = "{n}".into();
    let paths: Vec<PathBuf> = b.files.entries.iter().map(|e| e.path.clone()).collect();
    b.files.await_dates(paths, u64::MAX);
    press(&mut b);
    assert_eq!(on_disk(&d), ["1.jpg"], "{}", b.message);
}

fn swap(a: &Path, b: &Path) {
    let aside = a.with_extension("aside");
    fs::rename(a, &aside).unwrap();
    fs::rename(b, a).unwrap();
    fs::rename(aside, b).unwrap();
}
/// Two photos that hold their names, which another program swaps. `changed` is what it swaps.
fn neighbours(d: &Path, home: &Path, changed: [&str; 2], want: [&str; 2]) {
    let (s, mut b) = rename_window(d, home, "{original}");
    assert!(says(&s, &mut b, "Rename 2 files"));
    let seen = |b: &Bridge| b.files.entries.iter().map(|e| (e.stamp(), e.sidecar)).collect::<Vec<_>>();
    let before = seen(&b);
    let names = on_disk(d);
    swap(&d.join(changed[0]), &d.join(changed[1]));
    // Nothing of it has been taken in yet.
    b.act(Act::Rename);
    assert_eq!((b.message.as_str(), on_disk(d)), (AGAIN, names.clone()));
    // The list shows the swap, and the facts are still those from before.
    let start = Instant::now();
    while seen(&b) == before {
        b.collect_news();
        assert!(start.elapsed() < WAIT, "never listed again");
        std::thread::sleep(Duration::from_millis(10));
    }
    b.message.clear();
    b.act(Act::Rename);
    assert_eq!((b.message.as_str(), on_disk(d)), (AGAIN, names.clone()));
    assert!(!says(&s, &mut b, "Rename 2 files"));
    read_again(&mut b);
    press(&mut b);
    assert_eq!(on_disk(d).iter().filter(|n| !n.ends_with(".xmp")).count(), 2, "{}", b.message);
    // Each has the name that it holds itself.
    for name in want { assert_eq!(meta::original_name(&d.join(name)).ok().flatten().map(|n| n.to_lowercase()), Some(name.to_lowercase()), "{:?} {}", on_disk(d), b.message) }
    read_again(&mut b);
    b.act(Act::UndoRename);
    assert_eq!(on_disk(d), names, "{}", b.message);
}

#[test]
fn another_programs_rename_never_gives_a_neighbours_name() {
    let (d, home) = (scratch(), scratch());
    as_bridge_keeps(&d.join("a.jpg"), 24, "FIRST.JPG");
    as_bridge_keeps(&d.join("b.jpg"), 48, "SECOND-ONE.JPG");
    neighbours(&d, &home, ["a.jpg", "b.jpg"], ["FIRST.jpg", "SECOND-ONE.jpg"]);
    // What is in a.jpg now is what was in b.jpg, and gets that one's name.
    assert_eq!(meta::original_name(&d.join("a.jpg")).unwrap().as_deref(), Some("SECOND-ONE.JPG"));
}

#[test]
fn another_programs_swap_of_tag_files_never_gives_a_neighbours_name() {
    let (d, home) = (scratch(), scratch());
    for (n, stored) in [("a", "FIRST.ARW"), ("b", "SECOND-ONE.ARW")] {
        fs::write(d.join(format!("{n}.arw")), "a RAW photo").unwrap();
        fs::write(d.join(format!("{n}.xmp")), as_xmp(stored)).unwrap();
    }
    neighbours(&d, &home, ["a.xmp", "b.xmp"], ["FIRST.arw", "SECOND-ONE.arw"]);
}

#[test]
fn the_box_and_the_original_name_go_together() {
    let (d, home) = (scratch(), scratch());
    as_bridge_keeps(&d.join("a.jpg"), 24, "CAM1.JPG");
    picture(&d.join("b.jpg"));
    let (_s, mut b) = rename_window(&d, &home, "{original}_{n}");
    b.forms.rename.keep = true;
    b.patience.files = Duration::ZERO;
    b.act(Act::Rename);
    // What is known about a photo changes while the names are written.
    b.files.take_facts(d.join("a.jpg"), u64::MAX, Default::default());
    until(&mut b, "renamed or refused", |b| !b.moving.is_busy());
    assert_eq!((b.message.as_str(), on_disk(&d)), ("Renamed 2 files", vec!["CAM1_1.jpg".to_owned(), "b_2.jpg".into()]));
    assert_eq!((kept(&d, "CAM1_1.jpg"), kept(&d, "b_2.jpg")), (Some("CAM1.JPG".into()), Some("b.jpg".into())));
}

/// The job of a press with the box ticked, one half at a time. `meanwhile` comes before the
/// writing, or else between it and the rename.
fn job(d: &Path, home: &Path, pattern: &str, before: bool, meanwhile: impl FnOnce()) -> Bridge {
    let (_s, mut b) = rename_window(d, home, pattern);
    b.forms.rename.keep = true;
    let steps = b.rename_plan().unwrap();
    let photos: Vec<PathBuf> = steps.iter().map(|s| s.from.clone()).collect();
    let (pressed, from) = (b.pressed(), (b.history.place.clone(), 1));
    let mut meanwhile = Some(meanwhile);
    if before { meanwhile.take().unwrap()() }
    let named = name_all(&photos, steps, from, pressed, None, &Default::default(), &Default::default());
    if let Some(m) = meanwhile { m() }
    b.after_names(named, false);
    b
}
fn all_of(d: &Path) -> Vec<(String, Vec<u8>)> { on_disk(d).into_iter().map(|n| { let bytes = fs::read(d.join(&n)).unwrap(); (n, bytes) }).collect() }

/// Two photos that hold their names, and `changed`, which another program swaps after the press.
fn swapped_in_the_job(d: &Path, home: &Path, changed: [&str; 2], before: bool) {
    let mut after = vec![];
    let b = job(d, home, "{original}_{n}", before, || { swap(&d.join(changed[0]), &d.join(changed[1])); after = all_of(d) });
    let first = on_disk(d).remove(0);
    assert_eq!((b.message.clone(), on_disk(d)), (format!("Nothing was renamed: {first} was changed or given another name meanwhile"), after.iter().map(|f| f.0.clone()).collect()));
    assert!(all_of(d) == after, "a file was written to");
    assert_eq!(b.library.next_number, None);
}

#[test]
fn a_swap_while_the_job_looks_at_the_photos_is_refused() {
    let (d, home) = (scratch(), scratch());
    as_bridge_keeps(&d.join("a.jpg"), 24, "FIRST.JPG");
    as_bridge_keeps(&d.join("b.jpg"), 48, "SECOND-ONE.JPG");
    swapped_in_the_job(&d, &home, ["a.jpg", "b.jpg"], true);
}

fn two_raws(d: &Path) {
    for (n, stored) in [("a", "FIRST.ARW"), ("b", "SECOND-ONE.ARW")] {
        fs::write(d.join(format!("{n}.arw")), "a RAW photo").unwrap();
        fs::write(d.join(format!("{n}.xmp")), as_xmp(stored)).unwrap();
    }
}

#[test]
fn a_swap_of_tag_files_while_the_job_looks_at_the_photos_is_refused() {
    let (d, home) = (scratch(), scratch());
    two_raws(&d);
    swapped_in_the_job(&d, &home, ["a.xmp", "b.xmp"], true);
}

#[test]
fn a_swap_of_tag_files_while_the_names_are_written_is_refused() {
    let (d, home) = (scratch(), scratch());
    two_raws(&d);
    swapped_in_the_job(&d, &home, ["a.xmp", "b.xmp"], false);
}

#[test]
fn a_tag_file_that_the_job_writes_for_two_photos_is_no_change() {
    let (d, home) = (scratch(), scratch());
    for n in ["a.arw", "a.nef"] { fs::write(d.join(n), "a RAW photo").unwrap() }
    let b = job(&d, &home, "x_{original}", true, || {});
    assert_eq!((b.message.as_str(), on_disk(&d)), ("Renamed 2 files", vec!["x_a.arw".to_owned(), "x_a.nef".into(), "x_a.xmp".into()]));
}

#[test]
fn facts_that_arrive_one_by_one_make_no_new_plan() {
    let (d, home) = (scratch(), scratch());
    as_bridge_keeps(&d.join("a.jpg"), 24, "CAM1.JPG");
    as_bridge_keeps(&d.join("b.jpg"), 48, "CAM2.JPG");
    let (s, mut b) = rename_window(&d, &home, "{original}");
    assert!(says(&s, &mut b, "Rename 2 files"));
    let paths: Vec<PathBuf> = b.files.entries.iter().map(|e| e.path.clone()).collect();
    let made = |b: &mut Bridge| { let before = PLANS.get(); s.rest(b); PLANS.get() - before };
    let arrives = |b: &mut Bridge, n: usize| { let f = bridgecraft_core::facts::read(&paths[n]); b.files.take_facts(paths[n].clone(), u64::MAX, f); };
    b.files.await_dates(paths.clone(), u64::MAX);
    made(&mut b);
    arrives(&mut b, 0);
    assert_eq!((made(&mut b), says(&s, &mut b, "Rename 2 files")), (0, false));
    arrives(&mut b, 1);
    assert_eq!((made(&mut b), says(&s, &mut b, "Rename 2 files")), (1, true));
}
