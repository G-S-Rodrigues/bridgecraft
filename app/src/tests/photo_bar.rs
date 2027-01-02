//! The row of small photos below the large one, the number of the photo, and the line under it.
use super::*;
use crate::lang;
use egui::{Key, Modifiers};

/// A photo that is cheap to decode and to enlarge.
pub(super) fn strip(p: &Path) { image::RgbImage::from_fn(360, 4, |x, _| image::Rgb([x as u8, 90, 90])).save(p).unwrap() }

/// The window on a folder with these files. A name that ends in `/` is a folder.
fn desk(files: &[&str], size: egui::Vec2) -> (Scratch, Screen, Bridge) {
    let (home, s, mut b) = unseen(files, size);
    s.rest(&mut b);
    (home, s, b)
}

/// The same before the grid was ever drawn, so that it hasn't asked for any picture.
pub(super) fn unseen(files: &[&str], size: egui::Vec2) -> (Scratch, Screen, Bridge) {
    let home = scratch();
    let dir = home.join("in");
    fs::create_dir(&dir).unwrap();
    for n in files {
        let p = dir.join(n);
        match Path::new(n).extension().and_then(|e| e.to_str()) {
            _ if n.ends_with('/') => fs::create_dir(p).unwrap(),
            // To measure the large photo's place, one that is higher than a strip.
            Some("png") if n.starts_with("big") => picture(&p),
            Some("png" | "jpg") => strip(&p),
            _ => fs::write(p, "words").unwrap(),
        }
    }
    let s = Screen::new(size);
    let mut b = open(&s.ctx, &dir, &home);
    settle_files(&mut b);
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
    // The watcher would list the folder again and put the real files back.
    b.watcher.rest();
    b.files.replace(many);
    b.act(Act::Pick(1233));
    b.act(Act::Review(true));
    assert!(shows(&s, &mut b, "1\u{a0}234 of 1\u{a0}234"));
}

/// The dark patches that the text and the button stand on, over the photo.
fn patches(s: &Screen, b: &mut Bridge) -> Vec<Rect> {
    s.blocks(b).into_iter().filter(|r| r.fill == color::BG.gamma_multiply(0.8)).map(|r| r.at).collect()
}
/// The one at the right edge, which holds the photo bar's button.
fn button(s: &Screen, b: &mut Bridge) -> Rect {
    let right: Vec<Rect> = patches(s, b).into_iter().filter(|r| (r.max.x - (s.size.x - 8.0)).abs() <= 0.5).collect();
    assert_eq!(right.len(), 1, "one patch at the right edge");
    right[0]
}
/// Every piece of text on screen, with the colours of its letters.
fn coloured(s: &Screen, b: &mut Bridge) -> Vec<(Text, Vec<egui::Color32>)> {
    s.rest(b);
    s.shapes(b, vec![]).into_iter().filter_map(|c| {
        let egui::Shape::Text(t) = c.shape else { return None };
        let colours = t.galley.job.sections.iter().map(|section| t.override_text_color.unwrap_or(
            if section.format.color == egui::Color32::PLACEHOLDER { t.fallback_color } else { section.format.color })).collect();
        Some((Text { text: t.galley.text().into(), at: t.galley.rect.translate(t.pos.to_vec2()), clip: c.clip_rect, cut: t.galley.elided }, colours))
    }).collect()
}
/// What of a text can be seen.
fn seen(t: &Text) -> Rect { t.at.intersect(t.clip) }
const MESSAGE: &str = "something went wrong with a file, and this says at some length what it was and why";
/// A photo with a long name, five stars and a label, large.
fn marked(size: egui::Vec2) -> (Scratch, Screen, Bridge) {
    let name = format!("{}.png", "a-long-name-".repeat(5));
    let (home, s, mut b) = desk(&[name.as_str()], size);
    pick(&mut b, &name);
    b.act(Act::Tag(Edit::Rating(5)));
    b.act(Act::Tag(Edit::Label("Red".into())));
    settle_files(&mut b);
    b.act(Act::Review(true));
    (home, s, b)
}

#[test]
fn the_photo_has_the_whole_window() {
    let (_home, s, mut b) = desk(&["big1.png"], vec2(1360.0, 860.0));
    b.act(Act::Pick(0));
    b.act(Act::Review(true));
    b.look.photo_bar = false;
    assert_eq!(photo(&s, &mut b).height(), 860.0);
    assert!(!shows(&s, &mut b, "Close"));
    b.look.photo_bar = true;
    let with = photo(&s, &mut b);
    let cell = outline(&s, &mut b);
    assert!(with.max.y <= cell.min.y && cell.min.y - with.max.y <= 4.0, "it ends where the bar begins: {with:?}, {cell:?}");
    assert!(!shows(&s, &mut b, "Close"));
}

#[test]
fn a_message_has_a_line_of_its_own() {
    for size in [vec2(820.0, 520.0), vec2(1360.0, 860.0)] {
        let (_home, s, mut b) = marked(size);
        for bar in [true, false] {
            for l in lang::ALL {
                for zoomed in [false, true] {
                    lang::set(l);
                    b.look.photo_bar = bar;
                    if zoomed == b.closeup.says.is_empty() { b.act(Act::Zoom(crate::closeup::Zoom::Swap)) }
                    b.message = MESSAGE.into();
                    loaded(&s, &mut b);
                    let which = format!("{} at {} wide, bar {bar}, zoomed {zoomed}", l.code, size.x);
                    let texts = s.rest(&mut b);
                    let text = |what: &str| texts.iter().find(|t| t.text == what).unwrap_or_else(|| panic!("{which}: no {what}"));
                    let number = text(&crate::tr!("{at} of {all}", at = 1, all = 1));
                    let said = text(MESSAGE);
                    assert!(said.at.max.y <= number.at.min.y, "{which}: above the number: {:?} and {:?}", said.at, number.at);
                    assert!(Rect::from_min_size(pos2(0.0, 0.0), size).contains_rect(seen(said)), "{which}: in the window");
                    assert!(zoomed == !b.closeup.says.is_empty(), "{which}: {}", b.closeup.says);
                    if zoomed {
                        let zoom = text(&b.closeup.says);
                        assert!(said.at.max.y <= zoom.at.min.y && zoom.at.max.y <= number.at.min.y, "{which}: a line each");
                    }
                    let button = button(&s, &mut b);
                    assert!(!button.intersects(seen(said)), "{which}: touches the button");
                }
            }
        }
        lang::set(&lang::ALL[0]);
    }
}

#[test]
fn text_and_button_can_be_read_over_any_photo() {
    let red = crate::theme::label_color("Red").unwrap();
    for size in [vec2(820.0, 520.0), vec2(1360.0, 860.0)] {
        let (_home, s, mut b) = marked(size);
        for (bar, message) in [(true, ""), (true, MESSAGE), (false, ""), (false, MESSAGE)] {
            for l in lang::ALL {
                lang::set(l);
                b.look.photo_bar = bar;
                b.message = message.into();
                let which = format!("{} at {} wide, bar {bar}, message {}", l.code, size.x, !message.is_empty());
                let texts = coloured(&s, &mut b);
                let dark = patches(&s, &mut b);
                for (i, (one, _)) in texts.iter().enumerate() {
                    for (other, _) in &texts[i + 1..] {
                        let both = seen(one).intersect(seen(other));
                        assert!(both.width() <= 0.5 || both.height() <= 0.5, "{which}: {} overlaps {}", one.text, other.text);
                    }
                }
                let read = |what: &str, starts: bool| {
                    let found = texts.iter().find(|t| if starts { t.0.text.starts_with(what) } else { t.0.text == what });
                    let (t, colours) = found.unwrap_or_else(|| panic!("{which}: no {what}"));
                    assert!(t.clip.expand(0.5).contains_rect(t.at) && Rect::from_min_size(pos2(0.0, 0.0), size).contains_rect(t.at), "{which}: {what} is cut");
                    let patch = dark.iter().find(|p| p.expand(0.5).contains_rect(t.at)).unwrap_or_else(|| panic!("{which}: {what} is on no patch"));
                    assert!(colours.iter().all(|&c| c == color::TEXT || c == color::GOLD), "{which}: {what} is in {colours:?}");
                    *patch
                };
                read(&crate::tr!("{at} of {all}", at = 1, all = 1), false);
                read("a-long", true);
                read(&crate::text::facet_text(Facet::Rating, "5"), false);
                let line = read(crate::text::label_name("Red"), false);
                let dot = s.shapes(&mut b, vec![]).into_iter().any(|c| matches!(c.shape, egui::Shape::Circle(c) if c.fill == red && line.contains(c.center)));
                assert!(dot, "{which}: a dot in the label's colour");
                if !message.is_empty() {
                    // Shortened where it is longer than the window.
                    let (t, colours) = texts.iter().find(|t| t.0.text == message).unwrap_or_else(|| panic!("{which}: no message"));
                    assert!(dark.iter().any(|p| p.expand(0.5).contains_rect(seen(t))), "{which}: the message is on no patch");
                    assert!(colours.iter().all(|&c| c == color::TEXT), "{which}: the message is in {colours:?}");
                }
                // The button, on a patch of its own, also while the bar is off.
                let button = button(&s, &mut b);
                assert_eq!(button.size(), vec2(38.0, 30.0), "{which}");
                let low = if bar { outline(&s, &mut b).min.y } else { size.y };
                assert!(button.max.y <= low - 8.0 + 0.5 && button.max.y >= low - 16.0, "{which}: {button:?} above {low}");
            }
        }
        lang::set(&lang::ALL[0]);
    }
}

#[test]
fn clicks_go_through_the_text_and_not_through_the_button() {
    let (_home, s, mut b) = desk(&["big1.png", "big2.png"], vec2(1360.0, 860.0));
    pick(&mut b, "big2.png");
    b.act(Act::Review(true));
    b.look.photo_bar = false;
    loaded(&s, &mut b);
    let at = button(&s, &mut b).center();
    s.click(&mut b, at);
    assert!(b.look.photo_bar && b.closeup.says.is_empty(), "the button switches the bar and zooms nothing");
    loaded(&s, &mut b);
    let at = button(&s, &mut b).center();
    s.click(&mut b, at);
    assert!(!b.look.photo_bar && b.closeup.says.is_empty());
    loaded(&s, &mut b);

    let name = s.rest(&mut b).into_iter().find(|t| t.text == "big2.png").expect("the name").at.center();
    let button = |at: egui::Pos2, pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    s.frame(&mut b, vec![egui::Event::PointerMoved(name)]);
    s.frame(&mut b, vec![button(name, true)]);
    for n in 1..=6 { s.frame(&mut b, vec![egui::Event::PointerMoved(name + vec2(n as f32 * 100.0, 0.0))]); }
    s.frame(&mut b, vec![button(name + vec2(600.0, 0.0), false)]);
    glide(&s, &mut b);
    assert_eq!(current(&b), "big1.png", "a drag that starts on the name swipes the photo");

    loaded(&s, &mut b);
    let number = s.rest(&mut b).into_iter().find(|t| t.text == "1 of 2").expect("the number").at.center();
    s.click(&mut b, number);
    loaded(&s, &mut b);
    assert!(!b.closeup.says.is_empty(), "a click on the number zooms the photo in");
}

/// Names of so many photos.
pub(super) fn numbered_files(many: usize) -> Vec<String> { (0..many).map(|i| format!("p{i:03}.png")).collect() }
fn desk_of(many: usize, size: egui::Vec2) -> (Scratch, Screen, Bridge) { desk(&numbered_files(many).iter().map(String::as_str).collect::<Vec<_>>(), size) }
pub(super) fn unseen_of(many: usize, size: egui::Vec2) -> (Scratch, Screen, Bridge) { unseen(&numbered_files(many).iter().map(String::as_str).collect::<Vec<_>>(), size) }

/// Frames until no picture is on its way, then as many as things take to come to rest.
pub(super) fn loaded(s: &Screen, b: &mut Bridge) {
    let start = Instant::now();
    loop {
        s.rest(b);
        if b.thumbs.loading() == 0 { break }
        assert!(start.elapsed() < WAIT, "never happened: all loaded");
        std::thread::sleep(Duration::from_millis(5));
    }
    s.rest(b);
}

/// The one gold edge as wide as a photo's place in the bar, if there is one.
fn outline(s: &Screen, b: &mut Bridge) -> Rect {
    let all: Vec<Rect> = s.blocks(b).into_iter().filter(|r| r.edge == color::GOLD && (r.at.width() - 108.0).abs() < 0.5).map(|r| r.at).collect();
    assert_eq!(all.len(), 1, "the current photo is outlined in the bar");
    all[0]
}
fn middle_at(s: &Screen, b: &mut Bridge, x: f32) {
    let at = outline(s, b).center().x;
    assert!((at - x).abs() <= 1.0, "the outline's middle is at {at}, not {x}");
}
/// The large photo's rectangle.
fn photo(s: &Screen, b: &mut Bridge) -> Rect {
    loaded(s, b);
    let drawn = s.shapes(b, vec![]).into_iter().filter(|c| c.shape.texture_id() != egui::TextureId::default()).map(|c| c.shape.visual_bounding_rect());
    drawn.max_by(|a, b| a.area().total_cmp(&b.area())).expect("a photo")
}
pub(super) fn key_event(k: Key, pressed: bool, repeat: bool) -> egui::Event { egui::Event::Key { key: k, physical_key: None, pressed, repeat, modifiers: Modifiers::NONE } }
/// A key pressed and let go again, or else the next press would count as holding it.
pub(super) fn tap(s: &Screen, b: &mut Bridge, k: Key) { s.frame(b, vec![key_event(k, true, false), key_event(k, false, false)]); }
fn turn_wheel(s: &Screen, b: &mut Bridge, over: egui::Pos2, by: f32) {
    s.frame(b, vec![egui::Event::PointerMoved(over)]);
    s.frame(b, vec![egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, by), modifiers: Default::default(), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Wheel }]);
    for _ in 0..30 { s.frame(b, vec![]); }
}

#[test]
fn the_current_photo_stays_in_the_middle() {
    let (_home, mut s, mut b) = desk_of(40, vec2(1360.0, 860.0));
    b.act(Act::Pick(20));
    b.act(Act::Review(true));
    middle_at(&s, &mut b, 680.0);
    b.act(Act::Step(1));
    middle_at(&s, &mut b, 680.0);
    s.size = vec2(1100.0, 860.0);
    middle_at(&s, &mut b, 550.0);
    s.size = vec2(1360.0, 860.0);

    b.act(Act::Pick(0));
    let first = outline(&s, &mut b);
    assert!(first.min.x >= 0.0 && first.min.x <= 12.0, "at the left edge: {first:?}");
    b.act(Act::Pick(39));
    let last = outline(&s, &mut b);
    assert!(last.max.x <= 1360.0 && last.max.x >= 1348.0, "at the right edge: {last:?}");

    b.act(Act::Pick(20));
    let at = outline(&s, &mut b);
    turn_wheel(&s, &mut b, at.center(), -300.0);
    assert_eq!(b.files.cursor, 20);
    let slid = outline(&s, &mut b).center().x;
    assert!(slid < 600.0, "the wheel slides the row: {slid}");
    // A star changes a file, and the folder is listed again with the same files.
    let same = b.files.entries.clone();
    b.files.replace(same);
    middle_at(&s, &mut b, slid);
    tap(&s, &mut b, Key::ArrowRight);
    assert_eq!(b.files.cursor, 21);
    middle_at(&s, &mut b, 680.0);

    turn_wheel(&s, &mut b, pos2(680.0, at.center().y), -300.0);
    b.act(Act::Review(false));
    s.rest(&mut b);
    b.act(Act::Review(true));
    middle_at(&s, &mut b, 680.0);

    for (many, places) in [(1, vec![680.0]), (3, vec![564.0, 680.0, 796.0])] {
        let (_home, s, mut b) = desk_of(many, vec2(1360.0, 860.0));
        b.act(Act::Pick(0));
        b.act(Act::Review(true));
        for (i, x) in places.into_iter().enumerate() {
            b.act(Act::Pick(i));
            middle_at(&s, &mut b, x);
        }
    }
}

#[test]
fn the_bar_leaves_the_photo_its_room() {
    let size = vec2(820.0, 520.0);
    let (_home, s, mut b) = desk(&["big1.png", "big2.png"], size);
    b.act(Act::Pick(0));
    b.act(Act::Review(true));
    loaded(&s, &mut b);
    let cell = outline(&s, &mut b);
    assert!(cell.max.y < size.y && size.y - cell.min.y <= 140.0, "bar and line: {cell:?}");
    let with = photo(&s, &mut b);
    assert!(with.max.y <= cell.min.y, "{with:?} above {cell:?}");
    b.look.photo_bar = false;
    assert!(photo(&s, &mut b).height() > with.height() + 50.0);
}

fn click_with(s: &Screen, b: &mut Bridge, at: egui::Pos2, modifiers: Modifiers) {
    let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers };
    s.frame(b, vec![egui::Event::PointerMoved(at)]);
    s.frame(b, vec![button(true)]);
    s.frame(b, vec![button(false)]);
}

#[test]
fn a_click_in_the_bar_goes_there() {
    let (_home, s, mut b) = desk_of(30, vec2(1360.0, 860.0));
    b.act(Act::Pick(10));
    b.act(Act::Review(true));
    let two_on = |s: &Screen, b: &mut Bridge| outline(s, b).center() + vec2(2.0 * 116.0, 0.0);
    for (modifiers, to) in [(Modifiers::NONE, 12), (Modifiers::COMMAND, 14), (Modifiers::SHIFT, 16)] {
        let at = two_on(&s, &mut b);
        click_with(&s, &mut b, at, modifiers);
        assert_eq!((b.files.cursor, b.files.selected.len()), (to, 1));
        middle_at(&s, &mut b, 680.0);
    }
    let at = two_on(&s, &mut b);
    s.click(&mut b, at);
    s.click(&mut b, at);
    assert!(b.review && b.forms.dialog == Dialog::None && b.message.is_empty(), "a double click opens nothing: {}", b.message);
    s.rest(&mut b);
    let before = b.files.cursor;
    tap(&s, &mut b, Key::ArrowRight);
    assert_eq!(b.files.cursor, before + 1);
}

#[test]
fn marks_show_in_the_bar_at_once() {
    let (_home, s, mut b) = desk_of(5, vec2(1360.0, 860.0));
    b.act(Act::Pick(2));
    b.act(Act::Review(true));
    let cell = outline(&s, &mut b);
    /// What is drawn under the picture of the cell from `left`: stars, the dot of a label, and "Rejected".
    fn marks(s: &Screen, b: &mut Bridge, under: Rect) -> (usize, Vec<egui::Color32>, bool) {
        let (mut stars, mut dots, mut rejected) = (0, vec![], false);
        for c in s.shapes(b, vec![]) {
            if !under.contains(c.shape.visual_bounding_rect().center()) { continue }
            match &c.shape {
                egui::Shape::Mesh(m) if m.vertices.iter().all(|v| v.color == color::GOLD) => stars += 1,
                egui::Shape::Circle(c) => dots.push(c.fill),
                egui::Shape::Text(t) => rejected |= t.galley.text() == "Rejected",
                _ => {}
            }
        }
        (stars, dots, rejected)
    }
    let below = |r: Rect| Rect::from_min_max(pos2(r.min.x, r.max.y), pos2(r.max.x, r.max.y + 19.0));
    let red = crate::theme::label_color("Red").unwrap();
    assert_eq!(marks(&s, &mut b, below(cell)), (0, vec![], false));
    b.act(Act::Tag(Edit::Rating(3)));
    assert_eq!(marks(&s, &mut b, below(cell)), (3, vec![], false));
    b.act(Act::Tag(Edit::Label("Red".into())));
    assert_eq!(marks(&s, &mut b, below(cell)), (3, vec![red], false));
    b.act(Act::Tag(Edit::Rating(-1)));
    assert_eq!(marks(&s, &mut b, below(cell)), (0, vec![red], true));

    let next = b.files.at(3).unwrap().path.clone();
    b.files.tags.insert(next, bridgecraft_core::xmp::Tags { rating: 2, ..Default::default() });
    assert_eq!(marks(&s, &mut b, below(cell).translate(vec2(116.0, 0.0))), (2, vec![], false));
}

#[test]
fn the_grid_shows_the_photo_the_bar_ended_at() {
    let (_home, s, mut b) = desk_of(200, vec2(1360.0, 860.0));
    b.act(Act::Pick(0));
    b.act(Act::Review(true));
    outline(&s, &mut b);
    b.act(Act::Pick(150));
    outline(&s, &mut b);
    b.act(Act::Review(false));
    assert!(shows(&s, &mut b, "p150.png"));
}

/// Where in what was decoded each photo's large and small picture stand.
pub(super) fn twice(decoded: &[(PathBuf, u32)]) -> Vec<&PathBuf> {
    let mut seen = std::collections::HashSet::new();
    decoded.iter().map(|d| &d.0).filter(|p| !seen.insert(*p)).collect()
}
/// Photos whose small picture was begun after their large one.
pub(super) fn small_after_large(decoded: &[(PathBuf, u32)]) -> Vec<&PathBuf> {
    let large = |d: &(PathBuf, u32)| d.1 == crate::thumbs::PREVIEW;
    decoded.iter().enumerate().filter(|(i, d)| !large(d) && decoded[..*i].iter().any(|e| large(e) && e.0 == d.0)).map(|(_, d)| &d.0).collect()
}
fn all_there(b: &mut Bridge, places: std::ops::RangeInclusive<usize>) {
    for i in places {
        let p = b.files.at(i).unwrap().path.clone();
        assert!(b.thumbs.there(&p).is_some(), "no picture at {i}");
    }
}

#[test]
fn no_photo_is_decoded_twice() {
    let (_home, s, mut b) = unseen_of(40, vec2(1360.0, 860.0));
    b.act(Act::Pick(20));
    b.act(Act::Review(true));
    loaded(&s, &mut b);
    all_there(&mut b, 15..=25);
    let decoded = b.thumbs.decoded();
    assert_eq!(twice(&decoded), Vec::<&PathBuf>::new());
    assert_eq!(decoded.iter().filter(|d| d.1 == crate::thumbs::PREVIEW).count(), 12, "{decoded:?}");
    for _ in 0..8 {
        b.act(Act::Step(1));
        loaded(&s, &mut b);
    }
    assert_eq!(twice(&b.thumbs.decoded()), Vec::<&PathBuf>::new());
    b.act(Act::Pick(2));
    loaded(&s, &mut b);
    all_there(&mut b, 0..=7);
    assert_eq!(small_after_large(&b.thumbs.decoded()), Vec::<&PathBuf>::new());
}

#[test]
fn flicking_forward_decodes_nothing_twice() {
    for wide in [1360.0, 1920.0, 2560.0] {
        let (_home, s, mut b) = unseen_of(60, vec2(wide, 860.0));
        b.act(Act::Pick(0));
        b.act(Act::Review(true));
        loaded(&s, &mut b);
        for _ in 0..20 {
            b.act(Act::Step(1));
            s.frame(&mut b, vec![]);
        }
        loaded(&s, &mut b);
        assert_eq!(twice(&b.thumbs.decoded()), Vec::<&PathBuf>::new(), "{wide} wide");
    }
}

#[test]
fn a_bar_slid_far_away_still_gets_small_ones() {
    let (_home, s, mut b) = unseen_of(60, vec2(1360.0, 860.0));
    b.act(Act::Pick(0));
    b.act(Act::Review(true));
    loaded(&s, &mut b);
    let sizes = |b: &Bridge, at: usize| {
        let p = &b.files.at(at).unwrap().path;
        b.thumbs.decoded().into_iter().filter(|d| d.0 == *p).map(|d| d.1).collect::<Vec<_>>()
    };
    // Just ahead, where an arrow key gets to: one decoding for both.
    for at in 9..=11 { assert_eq!(sizes(&b, at), [crate::thumbs::PREVIEW], "place {at}") }
    let over = outline(&s, &mut b).center();
    turn_wheel(&s, &mut b, over, -4000.0);
    loaded(&s, &mut b);
    assert_eq!(b.files.cursor, 0);
    assert_eq!(sizes(&b, 35), [b.look.thumb], "far away, small");
    assert!((15..60).all(|at| !sizes(&b, at).contains(&crate::thumbs::PREVIEW)), "and no large one");
}

#[test]
fn other_files_have_an_icon_in_the_bar() {
    let (_home, s, mut b) = unseen(&["a/", "b.png", "c.txt", "d.png", "e.mp4", "f.pdf", "g.png"], vec2(1360.0, 860.0));
    pick(&mut b, "d.png");
    b.act(Act::Review(true));
    loaded(&s, &mut b);
    outline(&s, &mut b);
    let others: Vec<PathBuf> = b.files.entries.iter().filter(|e| !e.kind.is_photo()).map(|e| e.path.clone()).collect();
    assert_eq!(others.len(), 4);
    assert!(b.thumbs.decoded().iter().all(|d| !others.contains(&d.0)));
    assert!(others.iter().all(|p| !b.thumbs.asked_of(p)));
    assert_eq!(b.thumbs.icons_asked(), 0);
    assert!(shows(&s, &mut b, "TXT"), "a card of our own");
}

#[test]
fn a_held_arrow_leaves_nothing_behind() {
    let (_home, s, mut b) = unseen_of(60, vec2(1360.0, 860.0));
    b.act(Act::Pick(0));
    b.act(Act::Review(true));
    s.frame(&mut b, vec![]);
    for n in 0..40 {
        let cursor = b.files.cursor;
        s.frame(&mut b, vec![key_event(Key::ArrowRight, true, n > 0)]);
        // What was in the bar's sight in that frame.
        let from = (cursor as f32 * 116.0 - (1344.0 - 108.0) / 2.0).max(0.0);
        let sight = (from / 116.0) as usize..((from + 1344.0) / 116.0).ceil() as usize;
        for p in b.thumbs.bar_waiting() {
            let at = b.files.position(&p).unwrap();
            assert!(sight.contains(&at), "{at} waits, out of sight {sight:?}");
        }
    }
    s.frame(&mut b, vec![key_event(Key::ArrowRight, false, false)]);
    assert_eq!(b.files.cursor, 40);
    loaded(&s, &mut b);
    for i in 37..=48 {
        let p = b.files.at(i).unwrap().path.clone();
        assert!(b.thumbs.state_of(&p, b.look.thumb).0, "no large picture at {i}");
    }
    // And the row followed: its current photo is outlined, with a picture on each side.
    outline(&s, &mut b);
    all_there(&mut b, 35..=45);
    assert_eq!(small_after_large(&b.thumbs.decoded()), Vec::<&PathBuf>::new());
}

const B: Key = Key::B;

#[test]
fn b_and_the_button_switch_the_bar() {
    let (_home, s, mut b) = desk(&["big1.png", "big2.png"], vec2(1360.0, 860.0));
    b.act(Act::Pick(0));
    b.act(Act::Review(true));
    let with = photo(&s, &mut b).height();
    tap(&s, &mut b, B);
    assert!(!b.look.photo_bar);
    assert!(photo(&s, &mut b).height() > with + 50.0);
    tap(&s, &mut b, B);
    assert_eq!(photo(&s, &mut b).height(), with);

    for shown in [false, true] {
        // At the lower right of the photo's area.
        loaded(&s, &mut b);
        let at = button(&s, &mut b);
        let low = if b.look.photo_bar { outline(&s, &mut b).min.y } else { 860.0 };
        assert!(at.max.y <= low - 8.0 && at.max.y >= low - 16.0, "{at:?} above {low}");
        s.click(&mut b, at.center());
        assert_eq!(b.look.photo_bar, shown);
    }

    s.frame(&mut b, vec![key_event(B, true, false)]);
    for _ in 0..3 { s.frame(&mut b, vec![key_event(B, true, true)]); }
    s.frame(&mut b, vec![key_event(B, false, false)]);
    assert!(!b.look.photo_bar, "a held key switches once");
}

#[test]
fn switching_the_bar_decodes_nothing() {
    let (_home, s, mut b) = unseen_of(40, vec2(1360.0, 860.0));
    b.act(Act::Pick(5));
    b.act(Act::Review(true));
    loaded(&s, &mut b);
    let large = |s: &Screen, b: &mut Bridge| s.shapes(b, vec![]).into_iter().map(|c| (c.shape.visual_bounding_rect().area(), c.shape.texture_id()))
        .filter(|c| c.1 != egui::TextureId::default()).max_by(|a, b| a.0.total_cmp(&b.0)).map(|c| c.1);
    let before = (b.thumbs.decoded(), b.thumbs.requests(), large(&s, &mut b));
    for _ in 0..8 {
        tap(&s, &mut b, B);
        s.rest(&mut b);
    }
    assert_eq!((b.thumbs.decoded(), b.thumbs.requests(), large(&s, &mut b)), before);

    // With the bar's own requests still waiting.
    b.thumbs.let_the_bar(0);
    b.act(Act::Pick(30));
    s.rest(&mut b);
    let waiting = b.thumbs.bar_waiting();
    assert!(!waiting.is_empty());
    tap(&s, &mut b, B);
    s.rest(&mut b);
    assert!(b.thumbs.bar_waiting().is_empty() && waiting.iter().all(|p| !b.thumbs.asked_of(p)), "switched off, it takes them back");
    tap(&s, &mut b, B);
    s.rest(&mut b);
    assert_eq!(b.thumbs.bar_waiting(), waiting);
    b.thumbs.let_the_bar(1);
    loaded(&s, &mut b);
    assert_eq!(twice(&b.thumbs.decoded()), Vec::<&PathBuf>::new());
}

#[test]
fn b_does_nothing_elsewhere() {
    let (_home, s, mut b) = desk(&["a.png", "b.png"], vec2(1360.0, 860.0));
    pick(&mut b, "a.png");
    let still = |s: &Screen, b: &mut Bridge, wherever: &str| {
        tap(s, b, B);
        assert!(b.look.photo_bar, "{wherever}");
    };
    still(&s, &mut b, "in the grid");
    b.act(Act::View(View::Filmstrip));
    still(&s, &mut b, "in the Filmstrip view");
    b.act(Act::View(View::Thumbnails));
    b.act(Act::Find);
    s.rest(&mut b);
    assert!(s.ctx.memory(|m| m.focused().is_some()));
    still(&s, &mut b, "in the search box");
    b.act(Act::Review(true));
    s.rest(&mut b);
    tap(&s, &mut b, Key::F2);
    s.rest(&mut b);
    assert_eq!(b.forms.dialog, Dialog::Rename);
    still(&s, &mut b, "with the Rename window open");
    b.forms.dialog = Dialog::Keys;
    s.rest(&mut b);
    still(&s, &mut b, "with the list of keys open");
    b.forms.dialog = Dialog::None;
    s.rest(&mut b);
    // The large view has no menu of its own.
    egui::Popup::open_id(&s.ctx, egui::Id::unique("a menu"));
    still(&s, &mut b, "with a menu open");
    egui::Popup::close_all(&s.ctx);
    s.rest(&mut b);
    let find = |pressed| egui::Event::Key { key: Key::F, physical_key: None, pressed, repeat: false, modifiers: Modifiers::COMMAND };
    s.frame(&mut b, vec![find(true), find(false)]);
    assert!(b.look.photo_bar, "Ctrl+F is Find");
    s.rest(&mut b);
    b.act(Act::Review(true));
    s.rest(&mut b);
    s.ctx.memory_mut(|m| if let Some(id) = m.focused() { m.surrender_focus(id) });
    s.rest(&mut b);
    tap(&s, &mut b, B);
    assert!(!b.look.photo_bar, "and here it works");
}

#[test]
fn only_b_switches_the_bar() {
    let (_home, s, mut b) = desk(&["a.png", "b.png"], vec2(1360.0, 860.0));
    pick(&mut b, "a.png");
    b.act(Act::Review(true));
    s.rest(&mut b);
    // What a key could change here.
    let state = |b: &Bridge| (b.look.photo_bar, b.files.tags_of(&b.files.current().unwrap().path).rating, b.message.clone(), b.look.view, b.review);
    let before = state(&b);
    tap(&s, &mut b, Key::F);
    s.rest(&mut b);
    assert_eq!(state(&b), before, "F does nothing");
    tap(&s, &mut b, B);
    assert!(!b.look.photo_bar);
    tap(&s, &mut b, B);
    assert_eq!(state(&b), before);

    let ctrl = |key, pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::COMMAND };
    s.frame(&mut b, vec![ctrl(B, true), ctrl(B, false)]);
    s.rest(&mut b);
    assert_eq!(state(&b), before, "Ctrl+B does nothing");

    s.frame(&mut b, vec![key_event(B, true, false)]);
    for _ in 0..3 { s.frame(&mut b, vec![key_event(B, true, true)]); }
    s.frame(&mut b, vec![key_event(B, false, false)]);
    assert!(!b.look.photo_bar, "a held key switches once");
    tap(&s, &mut b, B);

    // Held with Ctrl, which is let go first.
    s.frame(&mut b, vec![ctrl(B, true)]);
    for _ in 0..3 { s.frame(&mut b, vec![key_event(B, true, true)]); }
    s.frame(&mut b, vec![key_event(B, false, false)]);
    s.rest(&mut b);
    assert_eq!(state(&b), before, "Ctrl let go first");

    let at = button(&s, &mut b).center();
    s.frame(&mut b, vec![egui::Event::PointerMoved(at)]);
    glide(&s, &mut b);
    let said = s.frame(&mut b, vec![]);
    assert!(said.iter().any(|t| t.text.starts_with("Show or hide the photo bar") && t.text.ends_with("(B)")), "the button's tooltip");

    b.act(Act::Review(false));
    let elsewhere = |s: &Screen, b: &mut Bridge, wherever: &str| {
        s.rest(b);
        assert!(s.ctx.memory(|m| m.focused().is_none()), "{wherever}: nothing has the keyboard");
        let before = (b.look.photo_bar, b.message.clone());
        tap(s, b, B);
        s.rest(b);
        assert_eq!((b.look.photo_bar, b.message.clone()), before, "{wherever}");
    };
    for (view, wherever) in [(View::Thumbnails, "grid"), (View::Filmstrip, "Filmstrip view"), (View::Map, "map"), (View::Timeline, "timeline")] {
        b.act(Act::View(view));
        elsewhere(&s, &mut b, wherever);
    }
    b.act(Act::View(View::Thumbnails));
    b.forms.dialog = Dialog::Keys;
    let listed = s.rest(&mut b);
    let line = listed.iter().find(|t| t.text == "Show or hide the photo bar").expect("its line").at.center().y;
    assert!(listed.iter().any(|t| t.text == "B" && (t.at.center().y - line).abs() < 4.0), "B on its line");
    assert!(!listed.iter().any(|t| t.text == "F"), "no line with F alone");
    b.forms.dialog = Dialog::None;

    let relay = bridgecraft_room::relay::start();
    (b.together.relay, b.together.name) = (bridgecraft_room::line::Relay::Here(relay.port), "Ann".into());
    b.act(Act::StartRoom);
    assert!(b.in_room());
    elsewhere(&s, &mut b, "in a room");

    // In a window of its own: Ctrl+F hands the keyboard to the search box once the grid is drawn.
    let (_home, s, mut b) = desk(&["a.png"], vec2(1360.0, 860.0));
    b.act(Act::Pick(0));
    b.act(Act::Review(true));
    s.rest(&mut b);
    s.frame(&mut b, vec![ctrl(Key::F, true), ctrl(Key::F, false)]);
    s.rest(&mut b);
    assert!(b.look.photo_bar, "Ctrl+F doesn't switch the bar");
}

/// Frames for as long as a row that slides on takes to stop.
fn glide(s: &Screen, b: &mut Bridge) { for _ in 0..180 { s.frame(b, vec![]); } }

#[test]
fn the_bar_finds_the_photo_when_the_row_changes() {
    let (_home, mut s, mut b) = desk_of(60, vec2(1360.0, 860.0));
    // The list is changed by hand here, and the watcher would put the real one back.
    b.watcher.rest();
    let all = b.files.entries.clone();
    b.files.replace(all.iter().filter(|e| e.name.as_str() < "p014.png").cloned().collect());
    b.act(Act::Pick(5));
    b.act(Act::Review(true));
    glide(&s, &mut b);
    b.act(Act::Review(false));
    b.files.replace(all);
    b.act(Act::Pick(40));
    b.act(Act::Review(true));
    glide(&s, &mut b);
    middle_at(&s, &mut b, 680.0);

    s.size = vec2(1936.0, 860.0);
    b.act(Act::Pick(59));
    glide(&s, &mut b);
    s.size = vec2(1360.0, 860.0);
    glide(&s, &mut b);
    let last = outline(&s, &mut b);
    assert!(last.max.x <= 1360.0 && last.max.x >= 1348.0, "{last:?}");

    // Thrown with the mouse, and an arrow key while the row still moves.
    b.act(Act::Pick(30));
    glide(&s, &mut b);
    let y = outline(&s, &mut b).center().y;
    let button = |x: f32, pressed| egui::Event::PointerButton { pos: pos2(x, y), button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    s.frame(&mut b, vec![egui::Event::PointerMoved(pos2(900.0, y))]);
    s.frame(&mut b, vec![button(900.0, true)]);
    for x in [860.0, 820.0, 780.0] { s.frame(&mut b, vec![egui::Event::PointerMoved(pos2(x, y))]); }
    s.frame(&mut b, vec![button(780.0, false)]);
    tap(&s, &mut b, Key::ArrowRight);
    assert_eq!(b.files.cursor, 31);
    glide(&s, &mut b);
    middle_at(&s, &mut b, 680.0);
}

#[test]
fn the_current_photo_is_read_before_those_of_the_bar() {
    let (_home, s, mut b) = desk_of(40, vec2(1360.0, 860.0));
    b.act(Act::Pick(20));
    b.act(Act::Review(true));
    s.rest(&mut b);
    // As in a folder that is still being read.
    b.files.tags.clear();
    b.files.facts.clear();
    b.look.on_screen.clear();
    // Not a whole frame, which would hand the list on to the reader.
    let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(pos2(0.0, 0.0), s.size)), ..Default::default() };
    s.ctx.run_ui(input, |ui| b.review_screen(ui, &mut vec![])).textures_delta.clear();
    assert_eq!(b.look.on_screen.first(), b.files.current().map(|e| &e.path));
}

/// The scroll bar below the cells: its track and its handle, if there is one.
fn scroll_bar(s: &Screen, b: &mut Bridge) -> Option<(Rect, Rect)> {
    let mut found: Vec<Rect> = s.shapes(b, vec![]).into_iter().filter_map(|c| match c.shape { egui::Shape::Rect(r) => Some(r.rect), _ => None })
        .filter(|r| r.max.y > s.size.y - 0.5 && r.height() <= 10.5 && r.width() > 8.0)
        // Where it is caught, however thin it is drawn.
        .map(|r| Rect::from_min_max(pos2(r.min.x, r.max.y - 10.0), r.max)).collect();
    found.sort_by(|a, b| b.width().total_cmp(&a.width()));
    match found[..] { [] => None, [track, handle] => Some((track, handle)), _ => panic!("a track and a handle: {found:?}") }
}
fn bar(s: &Screen, b: &mut Bridge) -> (Rect, Rect) { scroll_bar(s, b).expect("a scroll bar") }
fn primary(at: egui::Pos2, pressed: bool) -> egui::Event { egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE } }
/// Takes the handle and puts its middle at `x`, in so many frames, and lets go.
fn drag_bar(s: &Screen, b: &mut Bridge, x: f32, frames: usize) {
    let from = bar(s, b).1.center();
    s.frame(b, vec![egui::Event::PointerMoved(from)]);
    s.frame(b, vec![primary(from, true)]);
    for n in 1..=frames { s.frame(b, vec![egui::Event::PointerMoved(pos2(from.x + (x - from.x) * n as f32 / frames as f32, from.y))]); }
    s.frame(b, vec![primary(pos2(x, from.y), false)]);
}
/// Where the large photo is drawn, and with what.
fn large_one(s: &Screen, b: &mut Bridge) -> (Rect, egui::TextureId) {
    s.shapes(b, vec![]).into_iter().map(|c| (c.shape.visual_bounding_rect(), c.shape.texture_id()))
        .filter(|c| c.1 != egui::TextureId::default()).max_by(|a, b| a.0.area().total_cmp(&b.0.area())).expect("a photo")
}
/// The gold edges of a current photo in the bar.
fn outlines(s: &Screen, b: &mut Bridge) -> usize { s.blocks(b).into_iter().filter(|r| r.edge == color::GOLD && (r.at.width() - 108.0).abs() < 0.5).count() }

/// How a scroll bar is drawn: how thick, and the colours of its track and its handle.
type Look = (f32, egui::Color32, egui::Color32);
/// The look of one, and where its handle is. It lies at the window's lower edge, or with `right_of`
/// stands right of that, the nearest to it: the side panels have bars of their own.
fn bar_look(s: &Screen, b: &mut Bridge, right_of: Option<f32>) -> (Look, Rect) {
    let lies = right_of.is_none();
    let thin: Vec<(Rect, egui::Color32)> = s.shapes(b, vec![]).into_iter().filter_map(|c| match c.shape { egui::Shape::Rect(r) => Some((r.rect, r.fill)), _ => None })
        .filter(|(r, _)| match right_of {
            None => r.max.y > s.size.y - 0.5 && r.height() <= 10.5 && r.width() > 8.0,
            Some(x) => r.min.x >= x && r.width() <= 10.5 && r.height() > 8.0,
        }).collect();
    let sides = |r: Rect| if lies { (r.y_range(), r.x_range()) } else { (r.x_range(), r.y_range()) };
    // Two that share both long edges, one inside the other: the track and its handle.
    let mut pairs: Vec<_> = thin.iter().flat_map(|t| thin.iter().map(move |h| (*t, *h))).filter(|((t, _), (h, _))| {
        let ((across, along), (h_across, h_along)) = (sides(*t), sides(*h));
        (across.min - h_across.min).abs() < 0.1 && (across.max - h_across.max).abs() < 0.1
            && along.min <= h_along.min && h_along.max <= along.max && h_along.span() < along.span()
    }).collect();
    pairs.sort_by(|a, b| a.0.0.min.x.total_cmp(&b.0.0.min.x));
    let ((track, back), (handle, front)) = *pairs.first().expect("a scroll bar");
    (((sides(track).0.span() * 10.0).round() / 10.0, back, front), handle)
}

#[test]
fn the_bar_looks_like_that_of_the_thumbnails() {
    // So many that the grid has a bar too.
    let (_home, s, mut b) = desk_of(60, vec2(1360.0, 860.0));
    // The bar fades in and out.
    let rest_at = |s: &Screen, b: &mut Bridge, at: egui::Pos2| { s.frame(b, vec![egui::Event::PointerMoved(at)]); glide(s, b); };
    let gold = |s: &Screen, b: &mut Bridge| s.blocks(b).into_iter().find(|r| r.edge == color::GOLD && r.at.width() > 100.0).expect("the current one").at;
    // The last of the first row, to know where the grid ends.
    b.act(Act::Pick(b.look.columns - 1));
    glide(&s, &mut b);
    let cell = gold(&s, &mut b);
    rest_at(&s, &mut b, cell.center());
    let (faint, handle) = bar_look(&s, &mut b, Some(cell.max.x));
    rest_at(&s, &mut b, handle.center());
    let (wide, _) = bar_look(&s, &mut b, Some(cell.max.x));
    assert_eq!((faint.0, wide.0), (2.0, 10.0));
    assert_ne!((faint.1, faint.2), (wide.1, wide.2));

    b.act(Act::Review(true));
    let away = pos2(680.0, 300.0);
    rest_at(&s, &mut b, away);
    loaded(&s, &mut b);
    assert_eq!(bar_look(&s, &mut b, None).0, faint, "the mouse on the large photo");
    let small = outline(&s, &mut b).center();
    rest_at(&s, &mut b, small);
    let (look, handle) = bar_look(&s, &mut b, None);
    assert_eq!(look, faint, "the mouse on a small photo");
    rest_at(&s, &mut b, pos2(handle.center().x, 859.5));
    assert_eq!(bar_look(&s, &mut b, None).0, wide, "the mouse on the bar");
    rest_at(&s, &mut b, away);
    assert_eq!(bar_look(&s, &mut b, None).0, faint, "and back");
}

#[test]
fn a_long_row_has_a_bar_that_is_always_seen() {
    let size = vec2(1360.0, 860.0);
    let mut high = vec![];
    for many in [60, 3] {
        let mut files = numbered_files(many - 1);
        files.push("big1.png".into());
        let (_home, s, mut b) = desk(&files.iter().map(String::as_str).collect::<Vec<_>>(), size);
        pick(&mut b, "big1.png");
        b.act(Act::Review(true));
        high.push(photo(&s, &mut b).height());
        let cell = outline(&s, &mut b);
        // The mouse is nowhere near.
        let found = scroll_bar(&s, &mut b);
        if many == 3 { assert!(found.is_none(), "a row that fits: {found:?}"); continue }
        let (track, handle) = found.expect("a scroll bar");
        let window = Rect::from_min_size(pos2(0.0, 0.0), size);
        assert!(window.contains_rect(track) && window.contains_rect(handle), "{track:?} {handle:?}");
        assert!(cell.max.y <= track.min.y, "no cell over it: {cell:?} {track:?}");
        assert!(handle.width() >= 40.0, "{handle:?}");

        let like = b.files.entries.iter().find(|e| e.name == "big1.png").unwrap().clone();
        let entries = (0..3000).map(|i| {
            let name = format!("{i:04}.png");
            bridgecraft_core::entry::Entry { path: like.path.with_file_name(&name), name, ..like.clone() }
        }).collect();
        // The watcher would list the folder again and put the real files back.
        b.watcher.rest();
        b.files.replace(entries);
        b.act(Act::Pick(1500));
        s.rest(&mut b);
        assert!(bar(&s, &mut b).1.width() >= 40.0);
    }
    assert_eq!(high[0], high[1], "the photo has one size in every folder");
}

#[test]
fn dragging_the_bar_moves_only_the_row() {
    let (_home, s, mut b) = desk_of(60, vec2(1360.0, 860.0));
    b.act(Act::Pick(20));
    b.act(Act::Review(true));
    loaded(&s, &mut b);
    let was = |s: &Screen, b: &mut Bridge| (b.files.cursor, picked(b).len(), s.rest(b).into_iter().find(|t| t.text.contains(" of ")).map(|t| t.text), large_one(s, b));
    let before = was(&s, &mut b);
    let cells = outline(&s, &mut b).center().y;
    drag_bar(&s, &mut b, 1360.0, 5);
    let (track, handle) = bar(&s, &mut b);
    assert!((handle.max.x - track.max.x).abs() <= 1.0, "at the end: {handle:?} in {track:?}");
    assert_eq!(outlines(&s, &mut b), 0, "the current photo is far off");
    assert_eq!(was(&s, &mut b), before);
    glide(&s, &mut b);
    assert_eq!(bar(&s, &mut b).1, handle, "and it stays there");
    tap(&s, &mut b, Key::ArrowRight);
    assert_eq!(b.files.cursor, 21);
    middle_at(&s, &mut b, 680.0);
    drag_bar(&s, &mut b, 1360.0, 5);
    s.click(&mut b, pos2(1360.0 - 8.0 - 54.0, cells));
    assert_eq!(b.files.cursor, 59, "the last photo is in sight there");

    // Thrown with the mouse, and the bar caught while the row still moves.
    b.act(Act::Pick(30));
    glide(&s, &mut b);
    s.frame(&mut b, vec![egui::Event::PointerMoved(pos2(900.0, cells))]);
    s.frame(&mut b, vec![primary(pos2(900.0, cells), true)]);
    for x in [860.0, 820.0, 780.0] { s.frame(&mut b, vec![egui::Event::PointerMoved(pos2(x, cells))]); }
    s.frame(&mut b, vec![primary(pos2(780.0, cells), false)]);
    let moving = bar(&s, &mut b).1;
    assert_ne!(bar(&s, &mut b).1, moving, "it slides on");
    let at = bar(&s, &mut b).1.center();
    s.frame(&mut b, vec![egui::Event::PointerMoved(at), primary(at, true)]);
    for _ in 0..3 { s.frame(&mut b, vec![]); }
    s.frame(&mut b, vec![primary(at, false)]);
    let left = bar(&s, &mut b).1;
    glide(&s, &mut b);
    assert_eq!(bar(&s, &mut b).1, left, "it stays where the bar left it");

    // The list gets longer.
    b.watcher.rest();
    let all = b.files.entries.clone();
    b.act(Act::Review(false));
    b.files.replace(all.iter().filter(|e| e.name.as_str() < "p030.png").cloned().collect());
    b.act(Act::Pick(20));
    b.act(Act::Review(true));
    glide(&s, &mut b);
    drag_bar(&s, &mut b, 0.0, 5);
    b.files.replace(all);
    glide(&s, &mut b);
    middle_at(&s, &mut b, 680.0);
}

#[test]
fn a_bar_dragged_far_leaves_nothing_behind() {
    let (_home, s, mut b) = unseen_of(200, vec2(1360.0, 860.0));
    b.thumbs.let_the_bar(0);
    b.act(Act::Pick(0));
    b.act(Act::Review(true));
    for _ in 0..12 { s.frame(&mut b, vec![]); }
    // The large ones around the current photo are made; what the bar asks for waits.
    let start = Instant::now();
    let large = |b: &Bridge| (0..=8).map(|i| b.files.at(i).unwrap().path.clone()).collect::<Vec<_>>();
    while !large(&b).iter().all(|p| b.thumbs.state_of(p, b.look.thumb).0) {
        assert!(start.elapsed() < WAIT, "never happened: the neighbours");
        s.frame(&mut b, vec![]);
        std::thread::sleep(Duration::from_millis(5));
    }
    let around = large(&b);
    // Which places are in sight, going by the handle.
    let sight = |s: &Screen, b: &mut Bridge| {
        let (track, handle) = bar(s, b);
        let from = (handle.min.x - track.min.x) / track.width() * (200.0 * 116.0 - 8.0);
        (from / 116.0) as usize..(((from + 1344.0) / 116.0).ceil() as usize).min(200)
    };
    let from = bar(&s, &mut b).1.center();
    s.frame(&mut b, vec![egui::Event::PointerMoved(from)]);
    s.frame(&mut b, vec![primary(from, true)]);
    for n in 1..=20 {
        // What was in sight when the frame was drawn: the bar moves the row at its end.
        let seen = sight(&s, &mut b);
        s.frame(&mut b, vec![egui::Event::PointerMoved(pos2(from.x + (1360.0 - from.x) * n as f32 / 20.0, from.y))]);
        for p in b.thumbs.bar_waiting() {
            let at = b.files.position(&p).unwrap();
            assert!(seen.contains(&at), "frame {n}: {at} waits, out of sight {seen:?}");
        }
    }
    s.frame(&mut b, vec![primary(pos2(1360.0, from.y), false)]);
    b.thumbs.let_the_bar(1);
    loaded(&s, &mut b);
    let seen = sight(&s, &mut b);
    assert!(seen.end == 200 && seen.start > 180, "{seen:?}");
    all_there(&mut b, seen.start..=199);
    for p in &around { assert!(b.thumbs.state_of(p, b.look.thumb).0, "no longer ready: {p:?}") }
    let far: Vec<PathBuf> = (15..200).map(|i| b.files.at(i).unwrap().path.clone()).collect();
    assert!(b.thumbs.decoded().iter().all(|d| d.1 != crate::thumbs::PREVIEW || !far.contains(&d.0)), "no large picture for a far one");
}

#[test]
fn a_click_on_the_buttons_patch_never_zooms() {
    let (_home, s, mut b) = desk(&["big1.png", "big2.png"], vec2(1360.0, 860.0));
    b.act(Act::Pick(0));
    b.act(Act::Review(true));
    loaded(&s, &mut b);
    let path = b.files.current().unwrap().path.clone();
    until(&mut b, "its size", |b| b.files.facts.contains_key(&path));
    // The corners, the middle of each side, and between the button and the edge beside it.
    for (x, y) in [(0.0, 0.0), (0.5, 0.0), (1.0, 0.0), (0.0, 0.5), (1.0, 0.5), (0.0, 1.0), (0.5, 1.0), (1.0, 1.0)] {
        let patch = button(&s, &mut b).shrink(0.5);
        let at = patch.min + vec2(x * patch.width(), y * patch.height());
        s.click(&mut b, at);
        s.rest(&mut b);
        assert!(b.closeup.says.is_empty(), "a click at {at:?} on {patch:?} zooms: {}", b.closeup.says);
    }
    // A click on the photo itself does.
    s.click(&mut b, pos2(680.0, 300.0));
    s.rest(&mut b);
    assert!(b.closeup.says.contains('%'), "{}", b.closeup.says);
}
