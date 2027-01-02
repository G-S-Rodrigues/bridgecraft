//! Tools > Contact sheet: the preview, page by page.
use super::*;
#[cfg(debug_assertions)]
use super::online::online;
use super::work::handed;
use crate::lang::{self, t};
use bridgecraft_core::sheet::{fitted, places, PAGE};
use eframe::egui::{Color32, Key, Modifiers, TextureId};
use std::collections::HashMap;

const SAVE: &str = "Save contact sheet";
const CANT: &str = "Can't be shown. Photos after it move up";

fn has(t: &[Text], what: &str) -> bool { t.iter().any(|t| t.text == what) }
fn all_text(t: &[Text]) -> Vec<&str> { t.iter().map(|t| t.text.as_str()).collect() }
fn name(n: usize) -> String { format!("p{n:02}") }
/// Small photos p00, p01 … in a folder of their own, and the window on them.
fn desk(photos: usize, size: egui::Vec2) -> (Scratch, Scratch, Screen, Bridge) {
    let (d, home) = (scratch(), scratch());
    for n in 0..photos { image::RgbImage::from_pixel(36, 24, image::Rgb([n as u8, 90, 90])).save(d.join(format!("{}.png", name(n)))).unwrap() }
    let s = Screen::new(size);
    let mut b = open(&s.ctx, &d, &home);
    settle_files(&mut b);
    (d, home, s, b)
}
fn wide() -> egui::Vec2 { vec2(1360.0, 860.0) }
fn ask(b: &mut Bridge) {
    assert!(Command::Sheet.enabled(b));
    b.act(Command::Sheet.act(b));
}
/// Draws frames until this holds.
fn wait(s: &Screen, b: &mut Bridge, what: &str, mut ok: impl FnMut(&Screen, &mut Bridge) -> bool) {
    let start = Instant::now();
    while !ok(s, b) {
        assert!(start.elapsed() < WAIT, "never happened: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}
/// The white page, if one is drawn.
fn page(s: &Screen, b: &mut Bridge) -> Option<Rect> {
    s.shapes(b, vec![]).into_iter().filter_map(|c| match c.shape {
        egui::Shape::Rect(r) if r.fill == Color32::WHITE && r.rect.width() > 200.0 => Some(r.rect),
        _ => None,
    }).next()
}
/// The pictures on the page: where each is drawn, and its texture.
fn pictures(s: &Screen, b: &mut Bridge) -> Vec<(Rect, TextureId)> {
    let Some(page) = page(s, b) else { return vec![] };
    s.shapes(b, vec![]).into_iter().filter_map(|c| match c.shape {
        egui::Shape::Mesh(m) if m.texture_id != TextureId::default() => Some((m.calc_bounds(), m.texture_id)),
        _ => None,
    }).filter(|(at, _)| page.contains(at.center())).collect()
}
fn there(s: &Screen, b: &mut Bridge, n: usize) { wait(s, b, "the pictures", |s, b| pictures(s, b).len() == n) }
fn key(s: &Screen, b: &mut Bridge, key: Key) { s.press(b, egui::KeyboardShortcut::new(Modifiers::NONE, key)) }
fn wheel(s: &Screen, b: &mut Bridge, unit: egui::MouseWheelUnit, by: f32, modifiers: Modifiers) {
    s.frame(b, vec![egui::Event::MouseWheel { unit, delta: vec2(0.0, by), modifiers, phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Wheel }]);
}
fn on_page(s: &Screen, b: &mut Bridge, n: usize, all: usize) {
    let t = s.rest(b);
    assert!(has(&t, &format!("Page {n} of {all}")), "page {n}: {:?}", all_text(&t));
}

#[test]
fn the_first_page_is_shown() {
    let (d, home) = (scratch(), scratch());
    for n in 0..8 { picture(&d.join(format!("{}.png", name(n)))) }
    // One that stands, and a name with letters that our font lacks.
    image::RgbImage::from_pixel(240, 360, image::Rgb([9, 90, 90])).save(d.join("o写真.png")).unwrap();
    picture(&d.join("z.png"));
    let s = Screen::new(wide());
    let mut b = open(&s.ctx, &d, &home);
    settle_files(&mut b);
    ask(&mut b);
    there(&s, &mut b, 9);
    let words = s.rest(&mut b);
    let shown: Vec<String> = b.sheet_photos().iter().take(9).map(|e| e.name.trim_end_matches(".png").replace(['写', '真'], "□")).collect();
    assert!(shown.contains(&"o□□".to_owned()));
    for n in &shown { assert!(has(&words, n), "{n}: {:?}", all_text(&words)) }
    let family = egui::FontId::new(16.0, egui::FontFamily::Name("sheet".into()));
    assert!(s.ctx.fonts_mut(|f| f.has_glyph(&family, '□') && f.has_glyph(&family, 'p')), "the box and the letters");
    assert!(has(&words, "Page 1 of 2") && has(&words, SAVE) && has(&words, "Back"), "{:?}", all_text(&words));
    assert!(!has(&words, "Cancel"));
    let page = page(&s, &mut b).unwrap();
    assert!((page.width() / page.height() - PAGE[0] / PAGE[1]).abs() < 0.01, "{page:?}");
    let scale = page.width() / PAGE[0];
    let drawn = pictures(&s, &mut b);
    let sizes: Vec<[u32; 2]> = b.sheet_photos().iter().take(9).map(|e| if e.name == "o写真.png" { [240, 360] } else { [360, 240] }).collect();
    for (n, (place, size)) in places(9).iter().zip(sizes).enumerate() {
        let [x, y, w, h] = fitted(size, [place.picture[2], place.picture[3]]);
        let wanted = Rect::from_min_size(page.min + vec2(place.picture[0] + x, place.picture[1] + y) * scale, vec2(w, h) * scale);
        assert!(drawn.iter().any(|(at, _)| (at.min - wanted.min).length() < 1.5 && (at.max - wanted.max).length() < 1.5), "{n}: {wanted:?} in {drawn:?}");
        // The name stands in its cell, below the photo.
        let cell = Rect::from_min_size(page.min + vec2(place.caption[0], place.caption[1]) * scale, vec2(place.caption[2], place.caption[3]) * scale);
        let text = words.iter().find(|w| w.text == shown[n]).unwrap();
        assert!(cell.expand(3.0).contains_rect(text.at), "{n}: {:?} not in {cell:?}", text.at);
    }
}

#[test]
fn only_this_page_and_the_next() {
    let (_d, _home, s, mut b) = desk(40, wide());
    let photos: Vec<PathBuf> = b.sheet_photos().iter().map(|e| e.path.clone()).collect();
    ask(&mut b);
    s.frame(&mut b, vec![]);
    let asked = |b: &Bridge| { let mut a = b.thumbs.of_sheet().0; a.sort(); a };
    assert_eq!(asked(&b), photos[..9]);
    there(&s, &mut b, 9);
    wait(&s, &mut b, "the next page", |s, b| { s.frame(b, vec![]); b.thumbs.of_sheet().0.len() == 18 });
    s.rest(&mut b);
    assert_eq!(asked(&b), photos[..18]);
}

#[test]
fn pages_turn() {
    let (_d, _home, s, mut b) = desk(63, wide());
    ask(&mut b);
    on_page(&s, &mut b, 1, 7);
    // Not before the first.
    for k in [Key::ArrowLeft, Key::ArrowUp, Key::PageUp] { key(&s, &mut b, k); on_page(&s, &mut b, 1, 7) }
    let mut at = 1;
    for (k, to) in [(Key::ArrowRight, 2), (Key::ArrowDown, 3), (Key::PageDown, 4), (Key::ArrowLeft, 3), (Key::ArrowUp, 2), (Key::PageUp, 1), (Key::End, 7), (Key::Home, 1)] {
        key(&s, &mut b, k);
        at = to;
        on_page(&s, &mut b, at, 7);
    }
    key(&s, &mut b, Key::End);
    // Not past the last.
    for k in [Key::ArrowRight, Key::ArrowDown, Key::PageDown] { key(&s, &mut b, k); on_page(&s, &mut b, 7, 7) }
    key(&s, &mut b, Key::Home);
    assert_eq!(at, 1);
    s.click_text(&mut b, ">");
    on_page(&s, &mut b, 2, 7);
    s.click_text(&mut b, "<");
    on_page(&s, &mut b, 1, 7);

    use egui::MouseWheelUnit::{Line, Point};
    // One page a notch.
    wheel(&s, &mut b, Line, -1.0, Modifiers::NONE);
    on_page(&s, &mut b, 2, 7);
    wheel(&s, &mut b, Line, -1.0, Modifiers::NONE);
    on_page(&s, &mut b, 3, 7);
    wheel(&s, &mut b, Line, 1.0, Modifiers::NONE);
    on_page(&s, &mut b, 2, 7);
    // A touchpad by 40 points.
    for _ in 0..3 { wheel(&s, &mut b, Point, -10.0, Modifiers::NONE) }
    on_page(&s, &mut b, 2, 7);
    wheel(&s, &mut b, Point, -10.0, Modifiers::NONE);
    on_page(&s, &mut b, 3, 7);
    wheel(&s, &mut b, Line, -1.0, Modifiers::COMMAND);
    on_page(&s, &mut b, 3, 7);

    // A key held down: a page each time, and only the last one's pictures are left in line.
    key(&s, &mut b, Key::Home);
    for _ in 0..5 {
        s.frame(&mut b, vec![egui::Event::Key { key: Key::PageDown, physical_key: None, pressed: true, repeat: true, modifiers: Modifiers::NONE }]);
    }
    // Page 7 may be asked for already, if page 6 was made between two frames.
    let last: Vec<PathBuf> = b.sheet_photos()[45..].iter().map(|e| e.path.clone()).collect();
    let around: Vec<PathBuf> = b.sheet_photos()[36..].iter().map(|e| e.path.clone()).collect();
    let (asked, waiting) = b.thumbs.of_sheet();
    assert!(waiting.iter().all(|p| last.contains(p)), "{waiting:?}");
    assert!(asked.iter().all(|p| around.contains(p)), "{asked:?}");
    on_page(&s, &mut b, 6, 7);
}

fn first(words: &[Text]) -> (String, egui::Pos2) {
    words.iter().filter(|w| w.text.starts_with('p') && w.text.ends_with(".png") && w.clip.contains_rect(w.at))
        .min_by(|a, b| a.at.min.y.total_cmp(&b.at.min.y).then(a.at.min.x.total_cmp(&b.at.min.x))).map(|w| (w.text.clone(), w.at.min)).expect("a name in sight")
}

#[test]
fn back_is_where_it_was() {
    for esc in [true, false] {
        let (_d, _home, s, mut b) = desk(60, vec2(1000.0, 600.0));
        s.rest(&mut b);
        b.act(Act::Click(7, egui::Modifiers::NONE));
        b.act(Act::Click(9, egui::Modifiers { command: true, ..Default::default() }));
        s.rest(&mut b);
        // Scrolled down by hand, so that what is current isn't in sight either.
        s.frame(&mut b, vec![egui::Event::PointerMoved(pos2(450.0, 300.0))]);
        wheel(&s, &mut b, egui::MouseWheelUnit::Point, -1500.0, Modifiers::NONE);
        for _ in 0..40 { s.frame(&mut b, vec![]); }
        let words = s.rest(&mut b);
        // The first name in sight, which is not the first of all.
        let sight = first(&words);
        assert_ne!(sight.0, "p00.png");
        let (selected, cursor) = (b.files.selected.clone(), current(&b).to_owned());
        ask(&mut b);
        s.rest(&mut b);
        key(&s, &mut b, Key::PageDown);
        if esc { key(&s, &mut b, Key::Escape) } else { s.click_text(&mut b, "Back") }
        let words = s.rest(&mut b);
        assert_eq!(b.forms.dialog, Dialog::None, "esc: {esc}");
        assert_eq!((b.files.selected.clone(), current(&b)), (selected, cursor.as_str()));
        assert_eq!(first(&words), sight);
    }
}

/// Five photos, the preview open on the first two.
fn two_of_five() -> (Scratch, Scratch, Screen, Bridge) {
    let (d, home, s, mut b) = desk(5, wide());
    b.act(Act::SelectNone);
    for at in [0, 1] { b.act(Act::Click(at, egui::Modifiers { command: true, ..Default::default() })) }
    ask(&mut b);
    there(&s, &mut b, 2);
    (d, home, s, b)
}
/// What is left of a selection is shown, and of an emptied one nothing: never all photos instead.
fn only(s: &Screen, b: &mut Bridge, left: usize, says: &str) {
    // The count is right before a renamed file has been read, and until then there is no page and no button.
    wait(s, b, says, |s, b| has(&s.frame(b, vec![]), says) && b.sheet_waits().is_none());
    let words = s.rest(b);
    assert_eq!(b.sheet_photos().len(), left);
    assert_eq!((has(&words, SAVE), page(s, b).is_some()), (left > 0, left > 0), "{:?}", all_text(&words));
}

#[test]
fn a_selection_renamed_away_gives_no_photos() {
    let (d, _home, s, mut b) = two_of_five();
    let away = |n: usize| fs::rename(d.join(format!("{}.png", name(n))), d.join(format!("q{n}.png"))).unwrap();
    away(0);
    b.act(Act::Refresh);
    only(&s, &mut b, 1, "1 photo on 1 page");
    away(1);
    b.act(Act::Refresh);
    only(&s, &mut b, 0, "0 photos on 0 pages");
    b.act(Act::MakeSheet);
    assert!(!b.moving.is_busy() && !d.join("Contact sheet.pdf").exists());
}

#[test]
fn a_selection_filtered_away_gives_no_photos() {
    let (_d, _home, s, mut b) = two_of_five();
    for (text, left, says) in [("p00", 1, "1 photo on 1 page"), ("p03", 0, "0 photos on 0 pages")] {
        b.files.filter.text = text.into();
        b.files.refilter();
        only(&s, &mut b, left, says);
    }
}

#[test]
fn nothing_is_marked_or_deleted() {
    let (d, _home, s, mut b) = desk(3, wide());
    b.act(Act::Pick(1));
    ask(&mut b);
    s.rest(&mut b);
    let listing = || { let mut all: Vec<_> = fs::read_dir(&*d).unwrap().map(|e| e.unwrap().file_name()).collect(); all.sort(); all };
    fn tags(b: &Bridge) -> Vec<String> { b.files.entries.iter().map(|e| format!("{:?}", b.files.tags_of(&e.path))).collect() }
    let before = (listing(), tags(&b), b.files.selected.clone());
    for (k, modifiers) in [(Key::Num5, Modifiers::NONE), (Key::R, Modifiers::NONE), (Key::X, Modifiers::NONE), (Key::Delete, Modifiers::NONE), (Key::F2, Modifiers::NONE),
        (Key::F5, Modifiers::NONE), (Key::Z, Modifiers::COMMAND), (Key::A, Modifiers::COMMAND)] {
        s.press(&mut b, egui::KeyboardShortcut::new(modifiers, k));
        s.rest(&mut b);
        assert_eq!(b.forms.dialog, Dialog::Sheet, "{k:?}");
        assert_eq!((listing(), tags(&b), b.files.selected.clone()), before, "{k:?}");
        assert!(b.message.is_empty() && !b.review, "{k:?}: {}", b.message);
    }
    assert!(page(&s, &mut b).is_some());
}

// The stand-in for an online-only file is in debug builds only.
#[cfg(debug_assertions)]
#[test]
fn a_photo_that_cannot_be_shown_says_so() {
    let (d, home) = (scratch(), scratch());
    for n in ["a.png", "b.png"] { picture(&d.join(n)) }
    fs::write(d.join("text.jpg"), "only some words").unwrap();
    online(&d.join("b.png"));
    let s = Screen::new(wide());
    let mut b = open(&s.ctx, &d, &home);
    until(&mut b, "all read", |b| b.is_all_read() && b.tagger.pending == 0);
    assert!(b.files.entries.iter().any(|e| e.name == "b.png" && e.online_only));
    ask(&mut b);
    there(&s, &mut b, 1);
    wait(&s, &mut b, "both say so", |s, b| s.frame(b, vec![]).iter().filter(|w| w.text == CANT).count() == 2);
    assert_eq!(pictures(&s, &mut b).len(), 1);
    assert!(b.thumbs.of_sheet().0.iter().all(|p| !p.ends_with("b.png")), "it would be downloaded");
    let words = s.rest(&mut b);
    for n in ["a", "b", "text"] { assert!(has(&words, n), "{n}: {:?}", all_text(&words)) }
}

/// The colour in the middle of each picture on the page.
fn colours(s: &Screen, b: &mut Bridge, seen: &mut HashMap<TextureId, Color32>) -> Vec<Color32> {
    let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), s.size)), ..Default::default() };
    let mut out = s.ctx.run_ui(input, |ui| b.frame(ui));
    for (id, deltas) in &out.textures_delta.set {
        for delta in deltas {
            let egui::ImageData::Color(img) = &delta.image;
            if let Some(middle) = img.pixels().get(img.pixels().len() / 2 + img.width() / 2) { seen.insert(*id, *middle); }
        }
    }
    out.textures_delta.clear();
    out.shapes.iter().filter_map(|c| match &c.shape { egui::Shape::Mesh(m) => seen.get(&m.texture_id).copied(), _ => None }).collect()
}

#[test]
fn it_follows_the_files() {
    let (d, _home, s, mut b) = desk(11, wide());
    let mut seen = HashMap::new();
    ask(&mut b);
    // Every frame that may bring a picture is looked at, so that its colour is known.
    wait(&s, &mut b, "the first page", |s, b| colours(s, b, &mut seen).len() == 9);
    // The second page's pictures are on their way: a frame that brings one has to be looked at too.
    let next: Vec<PathBuf> = b.sheet_photos()[9..].iter().map(|e| e.path.clone()).collect();
    wait(&s, &mut b, "the next page", |s, b| { colours(s, b, &mut seen); next.iter().all(|p| b.thumbs.sheet_made(p)) });
    key(&s, &mut b, Key::PageDown);
    wait(&s, &mut b, "the second page", |s, b| colours(s, b, &mut seen).len() == 2);
    on_page(&s, &mut b, 2, 2);
    for n in [9, 10] { fs::remove_file(d.join(format!("{}.png", name(n)))).unwrap() }
    wait(&s, &mut b, "the page that is left", |s, b| {
        let words = s.frame(b, vec![]);
        has(&words, "Page 1 of 1") && has(&words, &name(0))
    });
    // Changed on disk: its new colour.
    let blue = |c: &Color32| c.b() > 200 && c.r() < 60;
    assert_eq!(colours(&s, &mut b, &mut seen).len(), 9);
    assert!(!colours(&s, &mut b, &mut seen).iter().any(blue));
    image::RgbImage::from_pixel(48, 32, image::Rgb([20, 30, 240])).save(d.join("p00.png")).unwrap();
    b.act(Act::Refresh);
    wait(&s, &mut b, "the new colour", |s, b| colours(s, b, &mut seen).iter().any(blue));
    // Damaged on disk while in sight: the words, not the old picture.
    fs::write(d.join("p00.png"), "only some words").unwrap();
    // By itself the watcher tries an unreadable file for a quarter of a minute first.
    b.act(Act::Refresh);
    wait(&s, &mut b, "the words", |s, b| has(&s.frame(b, vec![]), CANT));
    there(&s, &mut b, 8);
    assert!(!colours(&s, &mut b, &mut seen).iter().any(blue));

    b.act(Act::Go(Place::Folder(d.parent().unwrap().into())));
    s.rest(&mut b);
    assert_eq!(b.forms.dialog, Dialog::None);
}

#[test]
fn it_costs_nothing_closed() {
    let (d, home) = (scratch(), scratch());
    // Larger than a sheet's picture, so that a texture of that size is one of the preview's.
    for n in 0..2 { image::RgbImage::from_pixel(900, 600, image::Rgb([n * 90, 90, 90])).save(d.join(format!("p{n}.png"))).unwrap() }
    let s = Screen::new(wide());
    let mut b = open(&s.ctx, &d, &home);
    settle_files(&mut b);
    let ready = |b: &mut Bridge| b.files.entries.iter().all(|e| b.thumbs.had(&e.path).is_some());
    wait(&s, &mut b, "the grid", |s, b| { s.frame(b, vec![]); ready(b) });
    s.rest(&mut b);
    let of_the_sheet = |s: &Screen| s.ctx.tex_manager().read().allocated().filter(|(_, m)| m.resolution[0] == 778).count();
    let own_font = |s: &Screen| s.ctx.fonts(|f| f.definitions().font_data.contains_key("sheet"));
    // The grid keeps no large photo by itself, and nothing would show if there were none to lose.
    b.thumbs.keep_at_most(1 << 30);
    b.thumbs.keep_one(d.join("kept"), egui::ColorImage::filled([64, 64], Color32::BLACK));
    let before = (b.thumbs.kept_photos(), b.thumbs.kept_bytes(), b.thumbs.requests());
    assert!(before.0 > 0 && before.1 > 0);
    assert!(!own_font(&s));
    ask(&mut b);
    there(&s, &mut b, 2);
    wait(&s, &mut b, "both", |s, b| { s.frame(b, vec![]); of_the_sheet(s) == 2 });
    assert!(own_font(&s) && b.sheet.holds_something());
    s.click_text(&mut b, "Back");
    s.rest(&mut b);
    assert_eq!((of_the_sheet(&s), b.thumbs.of_sheet().0.len()), (0, 0));
    assert!(!b.sheet.holds_something());
    assert_eq!((b.thumbs.kept_photos(), b.thumbs.kept_bytes()), (before.0, before.1));
    wait(&s, &mut b, "the grid again", |s, b| { s.frame(b, vec![]); ready(b) });
    let requests = b.thumbs.requests();
    for _ in 0..20 { s.frame(&mut b, vec![]); }
    assert_eq!(b.thumbs.requests(), requests);
}

#[test]
fn nothing_is_loaded_before_all_is_read() {
    let s = Screen::new(wide());
    let (_empty, _files, _home, mut b) = handed(&s.ctx, (0..3).map(|i| format!("{i}.jpg")));
    ask(&mut b);
    let words = s.rest(&mut b);
    assert!(has(&words, "3 files are still to be read. Try again in a moment, or refresh if it stays so") && has(&words, "Back"), "{:?}", all_text(&words));
    assert!(!words.iter().any(|w| w.text.starts_with("Page ")), "{:?}", all_text(&words));
    assert_eq!(page(&s, &mut b), None);
    assert!(b.thumbs.of_sheet().0.is_empty());
}

#[test]
fn it_fits_the_smallest_window() {
    let size = vec2(820.0, 520.0);
    let (d, _home, s, mut b) = desk(12, size);
    // Every line that the column can hold.
    picture(&d.join("写真.png"));
    fs::write(d.join("v.mp4"), "no photo").unwrap();
    b.act(Act::Refresh);
    // The old list is all read, so the new one has to be there before that says anything.
    until(&mut b, "the new files", |b| b.files.entries.len() == 14);
    settle_files(&mut b);
    b.act(Act::Pick(0));
    b.act(Act::Shift(true));
    b.act(Act::SelectAll);
    b.act(Act::Click(1, egui::Modifiers { command: true, ..Default::default() }));
    ask(&mut b);
    let screen = Rect::from_min_size(pos2(0.0, 0.0), size);
    let whole = |w: &Text| !w.cut && w.clip.expand(0.5).contains_rect(w.at) && screen.expand(0.5).contains_rect(w.at);
    for l in lang::ALL {
        lang::set(l);
        crate::fonts::use_brought(&s.ctx, l.code);
        // A message in red, as long as one there is.
        b.message = t("The contact sheet is still being made. Try again in a moment.").into();
        for _ in 0..2 { s.frame(&mut b, vec![]); }
        let words = s.frame(&mut b, vec![]);
        for w in &words { assert!(whole(w), "{}: \"{}\" is cut or out of sight, {:?} in {:?}", l.code, w.text, w.at, w.clip) }
        for want in [t(SAVE), t("Back"), "<", ">", b.message.as_str()] { assert!(has(&words, want), "{}: \"{want}\": {:?}", l.code, all_text(&words)) }
        let page = page(&s, &mut b).unwrap();
        assert!(screen.contains_rect(page), "{}: {page:?}", l.code);
    }
    lang::set(&lang::ALL[0]);
}
