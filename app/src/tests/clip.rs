//! Ctrl+C, Ctrl+X and Ctrl+V, as they reach the program.
use super::*;
use egui::{Event, Key, Modifiers, OutputCommand, ViewportCommand};
use crate::app::Dialog;
use crate::lang::t;
use crate::moving::{Answer, Doing};
use bridgecraft_core::rename;
use std::io::Write;

/// The window as eframe drives it: the input goes through the hook first, and text that was asked
/// for from the clipboard arrives two frames later.
struct Window {
    s: Screen,
    /// What is on the clipboard.
    clip: Option<String>,
    /// Texts on their way in, each with the frames it still takes.
    coming: Vec<(u8, String)>,
    /// By eframe's own hook, or by the rules of Windows or of the others.
    windows: Option<bool>,
}
/// What one frame asked for.
struct Seen { paste: bool, again: bool }

impl Window {
    fn new(s: Screen) -> Window { Window { s, clip: None, coming: vec![], windows: None } }

    fn hand(&self, b: &mut Bridge, raw: &mut egui::RawInput) {
        match self.windows {
            None => eframe::App::raw_input_hook(b, &self.s.ctx, raw),
            Some(windows) => b.hand_on(&self.s.ctx, raw, windows),
        }
    }

    fn frame(&mut self, b: &mut Bridge, events: Vec<Event>) -> Seen {
        for c in &mut self.coming { c.0 -= 1 }
        let mut all: Vec<Event> = self.coming.iter().filter(|c| c.0 == 0).map(|c| Event::Paste(c.1.clone())).collect();
        self.coming.retain(|c| c.0 > 0);
        all.extend(events);
        let mut raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), self.s.size)), events: all, ..Default::default() };
        self.hand(b, &mut raw);
        let mut out = self.s.ctx.run_ui(raw, |ui| b.frame(ui));
        out.textures_delta.clear();
        for c in &out.platform_output.commands {
            if let OutputCommand::CopyText(text) = c { self.clip = Some(text.clone()) }
        }
        let view = &out.viewport_output[&egui::ViewportId::ROOT];
        let paste = view.commands.iter().any(|c| matches!(c, ViewportCommand::RequestPaste));
        if paste { if let Some(text) = &self.clip { self.coming.push((2, text.clone())) } }
        Seen { paste, again: view.repaint_delay.is_zero() }
    }

    /// Enough frames for a paste to arrive. Says whether one was asked for.
    fn settle(&mut self, b: &mut Bridge, events: Vec<Event>) -> bool {
        let asked = self.frame(b, events).paste;
        (0..4).fold(asked, |asked, _| self.frame(b, vec![]).paste || asked)
    }

    /// A key pressed and let go.
    fn tap(&mut self, b: &mut Bridge, key: Key, modifiers: Modifiers) -> bool { self.settle(b, tapped(key, modifiers)) }

    /// What the hook makes of these events.
    fn handed(&mut self, b: &mut Bridge, events: Vec<Event>) -> Vec<Event> {
        let mut raw = egui::RawInput { events, ..Default::default() };
        self.hand(b, &mut raw);
        raw.events
    }
}

fn tapped(key: Key, modifiers: Modifiers) -> Vec<Event> {
    [true, false].map(|pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }).into()
}
const CTRL: Modifiers = Modifiers::COMMAND;
/// Ctrl as Windows reports it.
const CONTROL: Modifiers = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
const SHIFT: Modifiers = Modifiers::SHIFT;

fn on_disk(d: &Path) -> Vec<String> {
    let mut all: Vec<String> = fs::read_dir(d).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    all.sort();
    all
}

fn desk() -> (Scratch, Scratch, Window, Bridge) {
    let (d, home) = (scratch(), scratch());
    picture(&d.join("a.png"));
    picture(&d.join("b.png"));
    let s = Screen::new(vec2(1360.0, 860.0));
    let mut b = open(&s.ctx, &d, &home);
    settle_files(&mut b);
    b.act(Act::Pick(0));
    s.rest(&mut b);
    (d, home, Window::new(s), b)
}

/// With the keyboard in a field that holds `hello`: the three keys do there what they do anywhere,
/// and nothing else happens.
fn text_works(w: &mut Window, b: &mut Bridge, d: &Path, what: &str, field: fn(&mut Bridge) -> String) {
    let (dialog, photos) = (b.forms.dialog, on_disk(d));
    assert!(w.s.ctx.memory(|m| m.focused().is_some()), "{what}: the field has the keyboard");
    assert_eq!(field(b), "hello", "{what}");
    w.tap(b, Key::A, CTRL);
    w.clip = None;
    w.tap(b, Key::C, CTRL);
    assert_eq!((w.clip.as_deref(), field(b).as_str()), (Some("hello"), "hello"), "{what}: Ctrl+C");
    w.clip = None;
    w.tap(b, Key::X, CTRL);
    assert_eq!((w.clip.as_deref(), field(b).as_str()), (Some("hello"), ""), "{what}: Ctrl+X");
    w.clip = Some("pasted".into());
    let first = w.frame(b, tapped(Key::V, CTRL));
    assert!(first.paste && field(b).is_empty(), "{what}: Ctrl+V asks");
    w.frame(b, vec![]);
    assert_eq!(field(b), "", "{what}: nothing is there yet");
    w.frame(b, vec![]);
    assert_eq!(field(b), "pasted", "{what}: two frames later");
    assert_eq!((b.forms.dialog, on_disk(d)), (dialog, photos), "{what}: nothing else happens");
}

/// Puts `hello` into the field that has the keyboard, in place of what it holds.
fn hello(w: &mut Window, b: &mut Bridge) {
    w.tap(b, Key::A, CTRL);
    w.settle(b, vec![Event::Text("hello".into())]);
}
fn leave(w: &mut Window, b: &mut Bridge) {
    w.tap(b, Key::Escape, Modifiers::NONE);
    w.settle(b, vec![]);
}

#[test]
fn the_clipboard_keys_work_on_text() {
    let (d, _home, mut w, mut b) = desk();

    // The rename window.
    b.act(Act::Ask(Dialog::Rename));
    b.forms.rename.pattern = "abc{n}".into();
    w.s.click_text(&mut b, "abc");
    hello(&mut w, &mut b);
    text_works(&mut w, &mut b, &d, "rename", |b| b.forms.rename.pattern.trim_end_matches("{n}").into());
    leave(&mut w, &mut b);

    // The search box.
    w.tap(&mut b, Key::F, CTRL);
    hello(&mut w, &mut b);
    text_works(&mut w, &mut b, &d, "search", |b| b.files.filter.text.clone());
    b.files.filter.text.clear();
    b.files.refilter();
    leave(&mut w, &mut b);

    // The name of a new collection.
    b.look.left_bottom = 1;
    w.s.click_text(&mut b, "New collection");
    hello(&mut w, &mut b);
    text_works(&mut w, &mut b, &d, "collection", |b| b.forms.new_collection.clone());
    leave(&mut w, &mut b);

    // The name of a new folder.
    b.act(Act::Ask(Dialog::NewFolder));
    w.settle(&mut b, vec![]);
    hello(&mut w, &mut b);
    text_works(&mut w, &mut b, &d, "new folder", |b| b.forms.new_folder.clone());
    leave(&mut w, &mut b);

    // The folder to move or copy to.
    b.act(Act::Pick(0));
    b.act(Act::Ask(Dialog::MoveFiles));
    w.settle(&mut b, vec![]);
    hello(&mut w, &mut b);
    text_works(&mut w, &mut b, &d, "move to", |b| b.forms.move_to.clone());
    leave(&mut w, &mut b);

    // The program to look for in "Add an app".
    b.act(Act::Ask(Dialog::AddApp));
    until(&mut b, "listed", |b| !b.adding.is_busy());
    b.adding.found.clear();
    w.settle(&mut b, vec![]);
    hello(&mut w, &mut b);
    text_works(&mut w, &mut b, &d, "add an app", |b| b.adding.find.clone());
    leave(&mut w, &mut b);

    // The chat of a room, as if a friend were in it.
    let relay = bridgecraft_room::relay::start();
    b.together.relay = bridgecraft_room::line::Relay::Here(relay.port);
    b.together.name = "Ann".into();
    settle(&mut b);
    b.act(Act::StartRoom);
    b.together.room.as_mut().expect("a room").friend = Some("Ben".into());
    w.settle(&mut b, vec![]);
    w.s.click_text(&mut b, "Say something");
    hello(&mut w, &mut b);
    text_works(&mut w, &mut b, &d, "chat", |b| b.together.room.as_ref().unwrap().typing.clone());
    b.act(Act::LeaveRoom(true));
}

#[test]
fn the_other_keys_for_it_do_the_same() {
    let (d, _home, mut w, mut b) = desk();
    w.windows = Some(true);

    w.tap(&mut b, Key::F, CTRL);
    hello(&mut w, &mut b);
    let pairs = [
        ((Key::Insert, CONTROL), (Key::Delete, SHIFT), (Key::Insert, SHIFT)),
        ((Key::Copy, Modifiers::NONE), (Key::Cut, Modifiers::NONE), (Key::Paste, Modifiers::NONE)),
    ];
    for (copy, cut, paste) in pairs {
        for round in 0..2 {
            w.tap(&mut b, Key::A, CTRL);
            w.clip = None;
            w.tap(&mut b, copy.0, copy.1);
            assert_eq!(w.clip.as_deref(), Some("hello"), "{copy:?}, round {round}");
            w.clip = None;
            w.tap(&mut b, cut.0, cut.1);
            assert_eq!((w.clip.as_deref(), b.files.filter.text.as_str()), (Some("hello"), ""), "{cut:?}, round {round}");
            assert!(w.tap(&mut b, paste.0, paste.1), "{paste:?} asks, round {round}");
            assert_eq!(b.files.filter.text, "hello", "{paste:?}, round {round}");
            assert!(w.s.ctx.input(|i| i.keys_down.is_empty()), "{paste:?} leaves no key held");
        }
    }
    w.tap(&mut b, Key::A, CTRL);
    assert!(w.tap(&mut b, Key::V, CTRL), "and Ctrl+V after them isn't taken for a held one");
    b.files.filter.text.clear();
    b.files.refilter();
    leave(&mut w, &mut b);

    // Outside a field they are the three keys, and Shift+Delete is nothing.
    b.act(Act::Pick(0));
    let (photos, dialog) = (on_disk(&d), b.forms.dialog);
    for (copy, cut, paste) in pairs {
        for (key, modifiers) in [copy, cut, paste, copy, cut, paste] {
            w.tap(&mut b, key, modifiers);
            assert_eq!((b.forms.dialog, on_disk(&d)), (dialog, photos.clone()), "{key:?}");
            assert!(w.s.ctx.input(|i| i.keys_down.is_empty()), "{key:?} leaves no key held");
        }
    }
    let pressed = |events: Vec<Event>| -> Vec<(Key, Modifiers)> {
        events.into_iter().filter_map(|e| match e { Event::Key { key, pressed: true, modifiers, .. } => Some((key, modifiers)), _ => None }).collect()
    };
    for (key, modifiers, means) in [(Key::Insert, CONTROL, Some(Key::C)), (Key::Insert, SHIFT, Some(Key::V)), (Key::Delete, SHIFT, None),
        (Key::Copy, Modifiers::NONE, Some(Key::C)), (Key::Cut, Modifiers::NONE, Some(Key::X)), (Key::Paste, Modifiers::NONE, Some(Key::V))] {
        let got = pressed(w.handed(&mut b, tapped(key, modifiers)));
        assert_eq!(got.iter().map(|g| g.0).collect::<Vec<_>>(), means.into_iter().collect::<Vec<_>>(), "{key:?}");
        assert!(got.iter().all(|g| g.1.command && !g.1.shift), "{key:?}: {got:?}");
    }
    // Elsewhere than on Windows those three are keys of their own.
    w.windows = Some(false);
    for (key, modifiers) in [(Key::Insert, CONTROL), (Key::Insert, SHIFT), (Key::Delete, SHIFT)] {
        assert_eq!(w.handed(&mut b, tapped(key, modifiers))[0], tapped(key, modifiers)[0], "{key:?}");
    }
}

#[test]
fn selected_text_in_a_label_is_what_is_copied() {
    let (_d, _home, mut w, mut b) = desk();
    // The lower of the two at the right is a label. The other is painted under the preview.
    let name = w.s.rest(&mut b).into_iter().filter(|t| t.text == "a.png" && t.at.min.x > 960.0).map(|t| t.at).max_by(|a, b| a.min.y.total_cmp(&b.min.y)).expect("the name at the right");
    let button = |pos, pressed| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    let (from, to) = (pos2(name.min.x + 1.0, name.center().y), pos2(name.max.x - 1.0, name.center().y));
    w.settle(&mut b, vec![Event::PointerMoved(from)]);
    w.frame(&mut b, vec![button(from, true)]);
    w.frame(&mut b, vec![Event::PointerMoved(to)]);
    w.frame(&mut b, vec![button(to, false)]);
    w.settle(&mut b, vec![]);
    assert!(w.s.ctx.memory(|m| m.focused().is_none()), "no field has the keyboard");

    assert!(w.handed(&mut b, tapped(Key::V, CTRL)).contains(&tapped(Key::V, CTRL)[0]), "a label takes no text, so Ctrl+V is the key V");
    assert!(w.handed(&mut b, tapped(Key::X, CTRL)).contains(&Event::Cut));
    w.clip = None;
    assert!(!w.tap(&mut b, Key::V, CTRL), "nothing is asked for");
    w.tap(&mut b, Key::C, CTRL);
    assert!(w.clip.as_deref().is_some_and(|c| c.contains("a.p")), "{:?}", w.clip);
}

#[test]
fn what_is_typed_after_a_paste_stays_after_it() {
    let (_d, _home, mut w, mut b) = desk();
    w.tap(&mut b, Key::F, CTRL);
    assert!(w.s.ctx.memory(|m| m.focused().is_some()));

    w.clip = Some("pasted".into());
    let mut events = tapped(Key::V, CTRL);
    events.push(Event::Text("x".into()));
    events.extend(tapped(Key::Enter, Modifiers::NONE));
    let first = w.frame(&mut b, events);
    assert!(first.paste && first.again, "the next frame is asked for");
    assert!(w.frame(&mut b, vec![]).again, "and the one with the text");
    w.frame(&mut b, vec![]);
    assert_eq!(b.files.filter.text, "pastedx");
    w.settle(&mut b, vec![]);

    // Without any text on the clipboard the letter comes all the same.
    b.files.filter.text.clear();
    b.files.refilter();
    w.tap(&mut b, Key::F, CTRL);
    w.clip = None;
    let mut events = tapped(Key::V, CTRL);
    events.push(Event::Text("y".into()));
    assert!(w.frame(&mut b, events).again);
    assert!(w.frame(&mut b, vec![]).again && w.frame(&mut b, vec![]).again);
    w.frame(&mut b, vec![]);
    assert_eq!(b.files.filter.text, "y");
    b.files.filter.text.clear();
    b.files.refilter();
    leave(&mut w, &mut b);

    // Ctrl+V right after Ctrl+F is meant for the search field, which hasn't the keyboard yet.
    assert!(w.s.ctx.memory(|m| m.focused().is_none()));
    let v = |events: &[Event]| events.iter().any(|e| matches!(e, Event::Key { key: Key::V, pressed: true, .. }));
    let mut both = tapped(Key::F, CTRL);
    both.extend(tapped(Key::V, CTRL));
    assert!(!v(&w.handed(&mut b, both.clone())), "in one frame");
    w.frame(&mut b, both);
    assert!(b.forms.find && !v(&w.handed(&mut b, tapped(Key::V, CTRL))), "and in the next one");
}

/// The large view has no search box, so what Ctrl+F asked for there waits until it is left.
#[test]
fn after_ctrl_f_in_the_large_view_the_keys_still_arrive() {
    let (_d, _home, mut w, mut b) = desk();
    b.act(Act::Review(true));
    w.settle(&mut b, vec![]);
    w.tap(&mut b, Key::F, CTRL);
    assert!(b.review && b.forms.find, "nothing has taken it");
    for key in [Key::C, Key::X] {
        assert!(w.handed(&mut b, tapped(key, CTRL)).contains(&tapped(key, CTRL)[0]), "{key:?}");
    }
}

// Copy, cut and paste of the photos themselves.

const COPIED: &str = "1 file ready to be copied. Paste it in another folder";

/// `in` with two pictures that differ and a RAW that has marks, and the empty folders `two` and `three`.
fn photos() -> (Scratch, Window, Bridge) {
    let home = scratch();
    for n in ["in", "two", "three"] { fs::create_dir(home.join(n)).unwrap() }
    for n in ["a.png", "b.png"] { picture(&home.join("in").join(n)) }
    // What follows a picture doesn't change it, and tells the two apart.
    fs::OpenOptions::new().append(true).open(home.join("in/b.png")).unwrap().write_all(b"b").unwrap();
    fs::write(home.join("in/raw.cr3"), "raw").unwrap();
    meta::edit(&home.join("in/raw.cr3"), &[Edit::Rating(4)]).unwrap();
    let s = Screen::new(vec2(1360.0, 860.0));
    let mut b = open(&s.ctx, &home.join("in"), &home);
    settle_files(&mut b);
    let mut w = Window::new(s);
    w.settle(&mut b, vec![]);
    (home, w, b)
}
const ALL: [&str; 3] = ["a.png", "b.png", "raw.cr3"];
const ON_DISK: [&str; 4] = ["a.png", "b.png", "raw.cr3", "raw.xmp"];

/// Opens a folder and waits for its list and for what the files say.
fn go(w: &mut Window, b: &mut Bridge, dir: &Path, files: &[&str]) {
    b.act(Act::Go(Place::Folder(dir.into())));
    listed(w, b, files);
}
fn listed(w: &mut Window, b: &mut Bridge, files: &[&str]) {
    until(b, "the list", |b| !b.moving.is_busy() && names(b) == files);
    settle_files(b);
    w.settle(b, vec![]);
}
fn pick(b: &mut Bridge, all: &[&str]) {
    let i: Vec<usize> = all.iter().map(|n| names(b).iter().position(|x| x == n).unwrap()).collect();
    b.act(Act::PickAll(i.clone(), i[0]))
}
fn done(b: &mut Bridge) { until(b, "the paste", |b| !b.moving.is_busy() && b.open.opening.is_none()) }
/// The next job waits until what this gives is dropped.
fn gate(b: &mut Bridge) -> std::sync::mpsc::Sender<()> {
    let (open, shut) = std::sync::mpsc::channel();
    b.moving.gate = Some(shut);
    b.patience.files = Duration::ZERO;
    open
}
fn pasting(b: &Bridge) -> bool { Command::PasteFiles.enabled(b) }
/// A Recycle Bin of our own.
fn bin(b: &mut Bridge) {
    b.to_bin = |all| {
        for p in all {
            let _ = fs::remove_file(p.with_extension("xmp"));
            fs::remove_file(p).map_err(|e| e.to_string())?;
        }
        Ok(())
    };
}
fn click(w: &mut Window, b: &mut Bridge, what: &str) {
    w.s.click_text(b, what);
    done(b);
}

#[test]
fn copied_photos_are_pasted_in_another_folder() {
    let (home, mut w, mut b) = photos();
    let long_ago = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    fs::File::options().write(true).open(home.join("in/a.png")).unwrap().set_modified(long_ago).unwrap();
    go(&mut w, &mut b, &home.join("two"), &[]);
    go(&mut w, &mut b, &home.join("in"), &ALL);
    pick(&mut b, &["a.png", "raw.cr3"]);
    w.tap(&mut b, Key::C, CTRL);
    assert_eq!(b.message, "2 files ready to be copied. Paste them in another folder");
    for (to, said) in [("two", "Copied 2 files to two"), ("three", "Copied 2 files to three")] {
        go(&mut w, &mut b, &home.join(to), &[]);
        w.tap(&mut b, Key::V, CTRL);
        listed(&mut w, &mut b, &["a.png", "raw.cr3"]);
        assert_eq!((picked(&b), b.message.as_str()), (vec!["a.png", "raw.cr3"], said));
        for d in ["in", to] {
            for n in ["a.png", "raw.cr3", "raw.xmp"] { assert!(home.join(d).join(n).exists(), "{d}/{n}") }
        }
        for n in ["a.png", "raw.cr3", "raw.xmp"] { assert_eq!(fs::read(home.join(to).join(n)).unwrap(), fs::read(home.join("in").join(n)).unwrap(), "{n}") }
        assert_eq!(fs::metadata(home.join(to).join("a.png")).unwrap().modified().unwrap(), long_ago);
    }
}

#[test]
fn cut_photos_move_when_they_are_pasted_and_come_back() {
    let (home, mut w, mut b) = photos();
    pick(&mut b, &["b.png", "raw.cr3"]);
    b.act(Act::NewCollection("Best".into()));
    w.tap(&mut b, Key::X, CTRL);
    assert_eq!(b.message, "2 files ready to be moved. They stay here until you paste them in another folder");
    assert_eq!(on_disk(&home.join("in")), ON_DISK, "nothing moves yet");
    go(&mut w, &mut b, &home.join("two"), &[]);
    w.tap(&mut b, Key::V, CTRL);
    listed(&mut w, &mut b, &["b.png", "raw.cr3"]);
    assert_eq!((on_disk(&home.join("in")), on_disk(&home.join("two"))), (vec!["a.png".to_owned()], ["b.png", "raw.cr3", "raw.xmp"].map(String::from).into()));
    assert_eq!((picked(&b), b.message.as_str()), (vec!["b.png", "raw.cr3"], "Moved 2 files to two"));
    assert!(b.library.collections["Best"].contains(&home.join("two/raw.cr3")) && !pasting(&b), "a cut is pasted once");
    w.tap(&mut b, Key::Z, CTRL);
    done(&mut b);
    assert_eq!((on_disk(&home.join("in")), on_disk(&home.join("two"))), (ON_DISK.map(String::from).into(), vec![]));
}

/// Another photo of that name.
fn theirs_at(p: &Path) {
    picture(p);
    fs::OpenOptions::new().append(true).open(p).unwrap().write_all(b"theirs").unwrap();
}

#[test]
fn a_taken_name_is_asked_about_when_pasting() {
    for cut in [false, true] {
        let (home, mut w, mut b) = photos();
        let two = home.join("two");
        for n in ["a.png", "b.png"] { theirs_at(&two.join(n)) }
        let theirs = |n: &str| fs::read(two.join(n)).is_ok_and(|t| t.ends_with(b"theirs"));
        b.act(Act::SelectAll);
        w.tap(&mut b, if cut { Key::X } else { Key::C }, CTRL);
        go(&mut w, &mut b, &two, &["a.png", "b.png"]);
        w.tap(&mut b, Key::V, CTRL);
        click(&mut w, &mut b, "Cancel");
        assert_eq!((b.forms.dialog, on_disk(&two).len(), on_disk(&home.join("in")).len()), (Dialog::None, 2, 4), "cut {cut}");
        assert!(pasting(&b), "cut {cut}: still waiting");
        w.tap(&mut b, Key::V, CTRL);
        click(&mut w, &mut b, "Leave those where they are");
        listed(&mut w, &mut b, &["a.png", "b.png", "raw.cr3"]);
        assert!(b.message.ends_with("Left 2 files where they were"), "{}", b.message);
        assert!(theirs("a.png") && theirs("b.png"));
        assert_eq!(pasting(&b), !cut, "what went of a cut is let go with the rest");
        if cut { continue }
        w.tap(&mut b, Key::V, CTRL);
        click(&mut w, &mut b, "Keep both");
        listed(&mut w, &mut b, &["a 2.png", "a.png", "b 2.png", "b.png", "raw 2.cr3", "raw.cr3"]);
        assert!(theirs("a.png") && theirs("b.png"));
    }
    // One of two: the words for one.
    let (home, mut w, mut b) = photos();
    theirs_at(&home.join("two/a.png"));
    pick(&mut b, &["a.png", "b.png"]);
    w.tap(&mut b, Key::X, CTRL);
    go(&mut w, &mut b, &home.join("two"), &["a.png"]);
    w.tap(&mut b, Key::V, CTRL);
    click(&mut w, &mut b, "Leave that one where it is");
    listed(&mut w, &mut b, &["a.png", "b.png"]);
    assert_eq!(b.message, "Moved 1 file to two. Left 1 file where it was");
    assert!(home.join("in/a.png").exists());
}

#[test]
fn pasting_into_the_same_folder_does_nothing_and_says_so() {
    let (home, mut w, mut b) = photos();
    for key in [Key::C, Key::X] {
        b.act(Act::SelectAll);
        w.tap(&mut b, key, CTRL);
        w.tap(&mut b, Key::V, CTRL);
        done(&mut b);
        assert_eq!((b.message.as_str(), on_disk(&home.join("in"))), ("These files are in that folder already", ON_DISK.map(String::from).into()));
        assert!(pasting(&b), "{key:?}: still there to paste");
    }
}

#[test]
fn what_is_gone_is_named_and_the_others_arrive() {
    let (home, mut w, mut b) = photos();
    b.act(Act::SelectAll);
    w.tap(&mut b, Key::C, CTRL);
    go(&mut w, &mut b, &home.join("two"), &[]);
    fs::remove_file(home.join("in/b.png")).unwrap();
    w.tap(&mut b, Key::V, CTRL);
    listed(&mut w, &mut b, &["a.png", "raw.cr3"]);
    assert_eq!(b.message, "Copied 2 files to two. Couldn't move b.png: it isn't there any more");
    go(&mut w, &mut b, &home.join("three"), &[]);
    fs::remove_dir(home.join("three")).unwrap();
    b.act(Act::Paste);
    done(&mut b);
    assert_eq!(b.message, "Couldn't move three: that folder isn't there");
}

#[cfg(debug_assertions)]
#[test]
fn a_copy_that_fails_leaves_nothing_half_made() {
    let (home, mut w, mut b) = photos();
    b.act(Act::SelectAll);
    w.tap(&mut b, Key::C, CTRL);
    go(&mut w, &mut b, &home.join("two"), &[]);
    super::online::online(&home.join("in/b.png"));
    w.tap(&mut b, Key::V, CTRL);
    listed(&mut w, &mut b, &["a.png", "raw.cr3"]);
    assert_eq!(on_disk(&home.join("two")), ["a.png", "raw.cr3", "raw.xmp"]);
    assert!(home.join("in/b.png").exists() && b.message.contains("Couldn't move b.png"), "{}", b.message);
}

#[test]
fn stopping_leaves_each_photo_whole() {
    let (home, mut w, mut b) = photos();
    b.act(Act::SelectAll);
    w.tap(&mut b, Key::X, CTRL);
    go(&mut w, &mut b, &home.join("two"), &[]);
    let held = gate(&mut b);
    w.tap(&mut b, Key::V, CTRL);
    assert_eq!(b.moving.text().as_deref(), Some("Moving 1 of 3…"));
    b.act(Act::StopMoving);
    drop(held);
    done(&mut b);
    assert_eq!(b.message, "Stopped before the rest");
    assert_eq!((on_disk(&home.join("in")), on_disk(&home.join("two"))), (ON_DISK.map(String::from).into(), vec![]));
    assert!(pasting(&b), "nothing went, so the cut still waits");
    w.tap(&mut b, Key::V, CTRL);
    listed(&mut w, &mut b, &ALL);
    assert_eq!((on_disk(&home.join("in")), on_disk(&home.join("two"))), (vec![], ON_DISK.map(String::from).into()));
}

#[test]
fn the_photos_are_followed_through_a_rename() {
    let (home, mut w, mut b) = photos();
    let (dir, two) = (home.join("in"), home.join("two"));
    let bytes = fs::read(dir.join("a.png")).unwrap();
    let step = |from: &str, to: &str| rename::Step { from: dir.join(from), to: dir.join(to) };
    pick(&mut b, &["a.png"]);
    w.tap(&mut b, Key::C, CTRL);
    b.run_rename(vec![step("a.png", "x.png")], false);
    // Two names swapped.
    b.run_rename(vec![step("x.png", "b.png"), step("b.png", "x.png")], false);
    assert_eq!(fs::read(dir.join("b.png")).unwrap(), bytes);
    go(&mut w, &mut b, &two, &[]);
    w.tap(&mut b, Key::V, CTRL);
    listed(&mut w, &mut b, &["b.png"]);
    assert_eq!(fs::read(two.join("b.png")).unwrap(), bytes);

    // One that was cut goes to the Bin, and another takes its name.
    go(&mut w, &mut b, &dir, &["b.png", "raw.cr3", "x.png"]);
    pick(&mut b, &["b.png", "raw.cr3"]);
    w.tap(&mut b, Key::X, CTRL);
    pick(&mut b, &["b.png"]);
    bin(&mut b);
    b.act(Act::Bin);
    listed(&mut w, &mut b, &["raw.cr3", "x.png"]);
    let other = fs::read(dir.join("x.png")).unwrap();
    b.run_rename(vec![step("x.png", "b.png")], false);
    go(&mut w, &mut b, &home.join("three"), &[]);
    w.tap(&mut b, Key::V, CTRL);
    listed(&mut w, &mut b, &["raw.cr3"]);
    assert_eq!(fs::read(dir.join("b.png")).unwrap(), other, "it stays");
}

#[test]
fn ctrl_z_after_pasted_copies_takes_back_nothing_older() {
    for older in ["rename", "move"] {
        let (home, mut w, mut b) = photos();
        let (dir, two, three) = (home.join("in"), home.join("two"), home.join("three"));
        if older == "rename" {
            b.run_rename(vec![rename::Step { from: dir.join("b.png"), to: dir.join("new.png") }], false);
            listed(&mut w, &mut b, &["a.png", "new.png", "raw.cr3"]);
        } else {
            pick(&mut b, &["b.png"]);
            b.act(Act::MoveFiles(three.clone(), false));
            listed(&mut w, &mut b, &["a.png", "raw.cr3"]);
        }
        let was = (on_disk(&dir), on_disk(&three));
        pick(&mut b, &["raw.cr3"]);
        w.tap(&mut b, Key::C, CTRL);
        // A paste that finds nothing to do leaves Undo as it was.
        w.tap(&mut b, Key::V, CTRL);
        done(&mut b);
        assert!(Command::Undo.enabled(&b), "{older}");
        go(&mut w, &mut b, &two, &[]);
        w.tap(&mut b, Key::V, CTRL);
        listed(&mut w, &mut b, &["raw.cr3"]);
        assert!(!Command::Undo.enabled(&b), "{older}");
        w.tap(&mut b, Key::Z, CTRL);
        done(&mut b);
        assert_eq!((on_disk(&dir), on_disk(&three), on_disk(&two)), (was.0, was.1, ["raw.cr3", "raw.xmp"].map(String::from).into()), "{older}");
    }
}

#[test]
fn what_is_chosen_meanwhile_stays_chosen() {
    let (home, mut w, mut b) = photos();
    let (two, three) = (home.join("two"), home.join("three"));
    picture(&two.join("c.png"));
    pick(&mut b, &["a.png"]);
    w.tap(&mut b, Key::C, CTRL);
    go(&mut w, &mut b, &two, &["c.png"]);

    // The question about the Recycle Bin is open when the paste ends.
    let held = gate(&mut b);
    w.tap(&mut b, Key::V, CTRL);
    pick(&mut b, &["c.png"]);
    b.act(Act::Ask(Dialog::Bin));
    drop(held);
    listed(&mut w, &mut b, &["a.png", "c.png"]);
    assert_eq!(picked(&b), ["c.png"]);
    bin(&mut b);
    b.act(Act::Bin);
    listed(&mut w, &mut b, &["a.png"]);

    // Another folder is open by then.
    go(&mut w, &mut b, &three, &[]);
    let held = gate(&mut b);
    w.tap(&mut b, Key::V, CTRL);
    go_while_busy(&mut b, &home.join("in"));
    pick(&mut b, &["b.png"]);
    drop(held);
    listed(&mut w, &mut b, &ALL);
    assert_eq!(picked(&b), ["b.png"]);

    // The large view is open.
    go(&mut w, &mut b, &two, &["a.png"]);
    fs::remove_file(three.join("a.png")).unwrap();
    picture(&three.join("c.png"));
    go(&mut w, &mut b, &three, &["c.png"]);
    pick(&mut b, &["c.png"]);
    b.act(Act::Review(true));
    let held = gate(&mut b);
    b.act(Act::Review(false));
    b.act(Act::Paste);
    b.act(Act::Review(true));
    drop(held);
    done(&mut b);
    until(&mut b, "both", |b| names(b) == ["a.png", "c.png"]);
    assert_eq!((b.review, picked(&b)), (true, vec!["c.png"]));
}
fn go_while_busy(b: &mut Bridge, dir: &Path) {
    b.act(Act::Go(Place::Folder(dir.into())));
    until(b, "the list", |b| names(b) == ALL);
}

#[test]
fn copy_cut_and_paste_wait() {
    let (home, mut w, mut b) = photos();
    let (dir, two) = (home.join("in"), home.join("two"));
    pick(&mut b, &["a.png"]);
    w.tap(&mut b, Key::C, CTRL);
    let waits = |w: &mut Window, b: &mut Bridge, why: &str| {
        // Not by keys, since a frame would take in what is waited for.
        for (n, act) in [Act::Take(false), Act::Take(true), Act::Paste].into_iter().enumerate() {
            b.message.clear();
            b.act(act);
            assert_eq!(b.message, why, "{n}");
        }
        w.settle(b, vec![]);
        // Marks that are being saved can have a file of their own beside the photo for a moment.
        assert_eq!(on_disk(&dir).iter().filter(|n| !n.ends_with(".tmp")).count(), 4, "{why}");
    };
    // Marks are being saved. Nothing takes them in until a frame comes.
    b.act(Act::Tag(Edit::Rating(3)));
    waits(&mut w, &mut b, "Still saving tags. Try again in a moment.");
    settle_files(&mut b);
    for (doing, why) in [(Doing::Move, "Files are still being moved. Try again in a moment."), (Doing::Sheet, "The contact sheet is still being made. Try again in a moment.")] {
        let held = gate(&mut b);
        b.set_off(two.clone(), 1, doing, |_, _| Answer::Did(Default::default()));
        waits(&mut w, &mut b, why);
        drop(held);
        done(&mut b);
    }
    // Photos that are still being read need no wait.
    b.patience.files = WAIT;
    go(&mut w, &mut b, &two, &[]);
    b.act(Act::Go(Place::Folder(dir.clone())));
    assert!(!b.is_all_read());
    b.act(Act::SelectAll);
    b.act(Act::Take(true));
    assert!(b.message.starts_with("3 files ready to be moved"), "{}", b.message);
    b.act(Act::Go(Place::Folder(two.clone())));
    b.act(Act::Paste);
    listed(&mut w, &mut b, &ALL);
    assert_eq!(on_disk(&two), ON_DISK);
}

#[test]
fn a_held_key_pastes_once() {
    let (home, mut w, mut b) = photos();
    let (two, three) = (home.join("two"), home.join("three"));
    pick(&mut b, &["raw.cr3"]);
    w.tap(&mut b, Key::C, CTRL);
    assert_eq!(b.message, COPIED);
    go(&mut w, &mut b, &two, &[]);
    let down = tapped(Key::V, CTRL)[0].clone();
    for _ in 0..4 { w.frame(&mut b, vec![down.clone()]); done(&mut b); }
    w.settle(&mut b, vec![tapped(Key::V, CTRL)[1].clone()]);
    listed(&mut w, &mut b, &["raw.cr3"]);
    assert_eq!(on_disk(&two), ["raw.cr3", "raw.xmp"]);

    // A second press while the first paste runs.
    go(&mut w, &mut b, &three, &[]);
    let held = gate(&mut b);
    w.tap(&mut b, Key::V, CTRL);
    w.tap(&mut b, Key::V, CTRL);
    assert_eq!(b.message, "Files are still being moved. Try again in a moment.");
    drop(held);
    listed(&mut w, &mut b, &["raw.cr3"]);
    assert_eq!(on_disk(&three), ["raw.cr3", "raw.xmp"]);
    // The refused press was a choice, so what arrived isn't selected.
    assert!(picked(&b).is_empty());
    pick(&mut b, &["raw.cr3"]);
    w.tap(&mut b, Key::X, CTRL);
    go(&mut w, &mut b, &two, &["raw.cr3"]);
    fs::remove_file(two.join("raw.cr3")).unwrap();
    fs::remove_file(two.join("raw.xmp")).unwrap();
    w.tap(&mut b, Key::V, CTRL);
    listed(&mut w, &mut b, &["raw.cr3"]);
    assert!(!pasting(&b), "a cut is used up");
}

#[test]
fn the_large_view_takes_all_selected_and_never_pastes() {
    let (home, mut w, mut b) = photos();
    let two = home.join("two");
    b.act(Act::SelectAll);
    b.act(Act::Review(true));
    w.settle(&mut b, vec![]);
    w.tap(&mut b, Key::C, CTRL);
    assert!(b.message.starts_with("3 files ready to be copied"), "{}", b.message);
    b.act(Act::Review(false));
    picture(&two.join("c.png"));
    go(&mut w, &mut b, &two, &["c.png"]);
    pick(&mut b, &["c.png"]);
    b.act(Act::Review(true));
    assert!(!pasting(&b));
    w.tap(&mut b, Key::V, CTRL);
    done(&mut b);
    assert_eq!(on_disk(&two), ["c.png"]);
    b.act(Act::Review(false));
    assert!(pasting(&b));

    // In a collection copying works and there is nowhere to paste.
    b.act(Act::NewCollection("Best".into()));
    b.act(Act::Go(Place::Collection("Best".into())));
    listed(&mut w, &mut b, &["c.png"]);
    assert!(!pasting(&b));
    pick(&mut b, &["c.png"]);
    w.tap(&mut b, Key::C, CTRL);
    assert_eq!(b.message, COPIED);
}

#[test]
fn the_menus_offer_all_three() {
    let (_home, mut w, mut b) = photos();
    pick(&mut b, &["a.png"]);
    w.tap(&mut b, Key::C, CTRL);
    let screen = Rect::from_min_size(pos2(0.0, 0.0), w.s.size);
    let whole = |w: &Text| !w.cut && w.clip.expand(0.5).contains_rect(w.at) && screen.expand(0.5).contains_rect(w.at);
    for l in crate::lang::ALL {
        crate::lang::set(l);
        crate::fonts::use_brought(&w.s.ctx, l.code);
        let want = [t("Cut"), t("Copy"), t("Paste")];
        let offered = |words: &[Text], menu: &str| {
            for want in want {
                let found = words.iter().find(|w| w.text == want).unwrap_or_else(|| panic!("{}: {menu} has no \"{want}\"", l.code));
                assert!(whole(found), "{}: \"{want}\" is cut in {menu}", l.code);
            }
        };
        w.s.click_text(&mut b, t("Edit"));
        offered(&w.s.rest(&mut b), "Edit");
        w.tap(&mut b, Key::Escape, Modifiers::NONE);
        // The one among the thumbnails, not the name at the right.
        let at = w.s.rest(&mut b).iter().find(|t| t.text == "a.png" && t.at.min.x > 200.0 && t.at.max.x < 960.0).unwrap().at.center();
        let button = |pressed| Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
        w.s.frame(&mut b, vec![Event::PointerMoved(at)]);
        w.s.frame(&mut b, vec![button(true)]);
        w.s.frame(&mut b, vec![button(false)]);
        offered(&w.s.rest(&mut b), "a photo's menu");
        w.tap(&mut b, Key::Escape, Modifiers::NONE);
    }
    crate::lang::set(&crate::lang::ALL[0]);
}

/// The preview of the contact sheet is a screen of its own, on which the three keys are for no photo.
#[test]
fn the_contact_sheet_preview_leaves_the_photos_alone() {
    let (home, mut w, mut b) = photos();
    let (dir, two) = (home.join("in"), home.join("two"));
    pick(&mut b, &["a.png"]);
    w.tap(&mut b, Key::X, CTRL);
    pick(&mut b, &["b.png"]);
    until(&mut b, "the sheet can be made", |b| b.sheet_waits().is_none());
    b.act(Command::Sheet.act(&b));
    w.settle(&mut b, vec![]);
    assert_eq!(b.forms.dialog, Dialog::Sheet);
    let said = b.message.clone();
    for key in [Key::C, Key::X, Key::V] {
        w.tap(&mut b, key, CTRL);
        done(&mut b);
        assert_eq!((b.forms.dialog, &b.message, on_disk(&dir).len()), (Dialog::Sheet, &said, 4), "{key:?}");
    }
    w.tap(&mut b, Key::Escape, Modifiers::NONE);
    assert_eq!(b.forms.dialog, Dialog::None);
    go(&mut w, &mut b, &two, &[]);
    w.tap(&mut b, Key::V, CTRL);
    listed(&mut w, &mut b, &["a.png"]);
    assert_eq!((on_disk(&two), on_disk(&dir).len()), (vec!["a.png".to_owned()], 3), "the cut made before it was still waiting");
}

/// `in` with two small photos that have a place, and an empty folder `two`.
fn two_photos() -> (Scratch, Window, Bridge) {
    let home = scratch();
    for n in ["in", "two"] { fs::create_dir(home.join(n)).unwrap() }
    for (n, lat) in [("a.jpg", 10.0), ("b.jpg", 20.0)] { super::map::photo_at(&home.join("in").join(n), lat, 40.0) }
    let s = Screen::new(vec2(1360.0, 860.0));
    let mut b = open(&s.ctx, &home.join("in"), &home);
    settle_files(&mut b);
    until(&mut b, "every header read", |b| b.files.facts.len() == 2);
    let mut w = Window::new(s);
    w.settle(&mut b, vec![]);
    (home, w, b)
}
/// How many pictures are drawn, and how many of them faded.
fn inked(w: &mut Window, b: &mut Bridge) -> (usize, usize) {
    let all: Vec<u8> = w.s.shapes(b, vec![]).into_iter().filter_map(|c| match c.shape {
        egui::Shape::Mesh(m) if m.texture_id != egui::TextureId::default() => m.vertices.first().map(|v| v.color.a()),
        egui::Shape::Rect(r) => r.brush.as_ref().filter(|p| p.fill_texture_id != egui::TextureId::default()).map(|_| r.fill.a()),
        _ => None,
    }).collect();
    (all.len(), all.iter().filter(|a| **a < 200).count())
}
/// How many of the two names among the files are faded. The one at the right never is.
fn faint_names(w: &mut Window, b: &mut Bridge) -> usize {
    w.s.shapes(b, vec![]).into_iter().filter(|c| match &c.shape {
        egui::Shape::Text(t) if ["a.jpg", "b.jpg"].contains(&t.galley.text()) && t.pos.x > 200.0 && t.pos.x < 960.0 => {
            let ink = t.override_text_color.or_else(|| t.galley.rows[0].row.visuals.mesh.vertices.first().map(|v| v.color)).filter(|c| *c != egui::Color32::PLACEHOLDER).unwrap_or(t.fallback_color);
            ink.a() < 200
        }
        _ => false,
    }).count()
}
/// Draws until so many pictures and names are faded, and at least `full` pictures are not: they arrive
/// one after another, so that nothing can be told from a single look.
fn looks(w: &mut Window, b: &mut Bridge, faded: (usize, usize), full: usize, what: &str) {
    let start = Instant::now();
    loop {
        b.thumbs.update(&w.s.ctx);
        w.s.rest(b);
        let ((all, faint), names) = (inked(w, b), faint_names(w, b));
        if (faint, names) == faded && all - faint >= full { return }
        assert!(start.elapsed() < WAIT, "{what}: {faint} of {all} pictures and {names} names are faded");
        std::thread::sleep(Duration::from_millis(5));
    }
}
fn framed(w: &mut Window, b: &mut Bridge) -> bool { w.s.blocks(b).iter().any(|k| k.edge == crate::theme::color::GOLD && k.at.width() > 60.0) }

#[test]
fn cut_photos_are_faded_in_every_view() {
    let (_home, mut w, mut b) = two_photos();
    let views = [View::Thumbnails, View::Details, View::List, View::Filmstrip, View::Map, View::Timeline];
    // A List row has an icon and no picture, and the map, the timeline and the photo bar show no names.
    let shows = [(1, 1), (1, 1), (0, 1), (1, 1), (1, 0), (1, 0), (1, 0)];
    for ((view, bar), one) in views.into_iter().map(|v| (v, false)).chain([(View::Thumbnails, true)]).zip(shows) {
        b.act(Act::Review(false));
        b.act(Act::View(view));
        pick(&mut b, &["a.jpg"]);
        // The strip under the map has the photos of a hotspot once one is clicked.
        if view == View::Map { let both = b.files.entries.iter().map(|e| e.path.clone()).collect(); b.act(Act::MapStrip(crate::map::Strip::Picked(both))) }
        if bar { b.act(Act::Review(true)); b.act(Act::PhotoBar(true)) }
        let what = format!("{view:?}, photo bar {bar}");
        // The neighbour stays as it is, beside the preview or the large photo.
        let full = if one.0 > 0 { 2 } else { 1 };
        b.act(Act::Take(true));
        looks(&mut w, &mut b, one, full, &what);
        assert!(framed(&mut w, &mut b), "{what}: the selected one keeps its frame");
        // Copied photos aren't marked, and all are still there.
        b.act(Act::Take(false));
        looks(&mut w, &mut b, (0, 0), full + one.0, &format!("{what}: after Ctrl+C"));
        b.act(Act::Take(true));
        looks(&mut w, &mut b, one, full, &what);
        b.act(Act::Review(false));
        w.tap(&mut b, Key::Escape, Modifiers::NONE);
        if bar { b.act(Act::Review(true)) }
        looks(&mut w, &mut b, (0, 0), full + one.0, &format!("{what}: after Esc"));
    }
}

#[test]
fn a_pasted_cut_is_no_longer_faded() {
    let (home, mut w, mut b) = two_photos();
    pick(&mut b, &["a.jpg"]);
    w.tap(&mut b, Key::X, CTRL);
    go(&mut w, &mut b, &home.join("two"), &[]);
    w.tap(&mut b, Key::V, CTRL);
    listed(&mut w, &mut b, &["a.jpg"]);
    // Among the thumbnails and at the right.
    looks(&mut w, &mut b, (0, 0), 2, "after the paste");
}

#[test]
fn esc_lets_go_of_a_cut() {
    let (home, mut w, mut b) = two_photos();
    let cut = |w: &mut Window, b: &mut Bridge| {
        pick(b, &["a.jpg"]);
        w.tap(b, Key::X, CTRL);
        assert!(pasting(b));
    };
    let esc = |w: &mut Window, b: &mut Bridge| { w.tap(b, Key::Escape, Modifiers::NONE); };
    cut(&mut w, &mut b);
    esc(&mut w, &mut b);
    assert!(!pasting(&b));
    assert_eq!(on_disk(&home.join("in")), ["a.jpg", "b.jpg"]);

    cut(&mut w, &mut b);
    b.act(Act::Review(true));
    w.settle(&mut b, vec![]);
    esc(&mut w, &mut b);
    assert!(!b.review && pasting(&b), "the first Esc leaves the large view");
    esc(&mut w, &mut b);
    assert!(!pasting(&b));

    cut(&mut w, &mut b);
    b.act(Act::Ask(Dialog::Bin));
    w.settle(&mut b, vec![]);
    esc(&mut w, &mut b);
    assert!(b.forms.dialog == Dialog::None && pasting(&b), "Esc closes only the question");

    pick(&mut b, &["a.jpg"]);
    w.tap(&mut b, Key::C, CTRL);
    esc(&mut w, &mut b);
    assert!(pasting(&b), "copied photos are still there to paste");
}

#[test]
fn cut_photos_stay_when_the_program_closes() {
    let (home, mut w, mut b) = two_photos();
    pick(&mut b, &["a.jpg"]);
    w.tap(&mut b, Key::X, CTRL);
    eframe::App::on_exit(&mut b, None);
    let s = Screen::new(vec2(1360.0, 860.0));
    let mut b = open(&s.ctx, &home.join("in"), &home);
    settle_files(&mut b);
    assert_eq!(on_disk(&home.join("in")), ["a.jpg", "b.jpg"]);
    assert!(!pasting(&b));
    looks(&mut Window::new(s), &mut b, (0, 0), 2, "the next start");
}

/// Between two real disks, which the container's `/tmp` and `/dev/shm` are.
#[cfg(target_os = "linux")]
#[test]
fn a_cut_to_another_disk_can_be_taken_back() {
    use std::os::unix::fs::MetadataExt;
    let (home, mut w, mut b) = photos();
    let keep = tempfile::tempdir_in("/dev/shm").unwrap();
    let (dir, other) = (home.join("in"), keep.path().canonicalize().unwrap());
    let disk = |p: &Path| fs::metadata(p).unwrap().dev();
    assert_ne!(disk(&dir), disk(&other), "two disks");
    let name = other.file_name().unwrap().to_str().unwrap().to_owned();
    bin(&mut b);
    pick(&mut b, &["b.png", "raw.cr3"]);
    w.tap(&mut b, Key::X, CTRL);
    go(&mut w, &mut b, &other, &[]);
    w.tap(&mut b, Key::V, CTRL);
    listed(&mut w, &mut b, &["b.png", "raw.cr3"]);
    assert_eq!((on_disk(&dir), on_disk(&other)), (vec!["a.png".to_owned()], ["b.png", "raw.cr3", "raw.xmp"].map(String::from).into()));
    assert_eq!(b.message, format!("Moved 2 files to {name}"));
    w.tap(&mut b, Key::Z, CTRL);
    listed(&mut w, &mut b, &[]);
    assert_eq!((on_disk(&dir), on_disk(&other)), (ON_DISK.map(String::from).into(), vec![]));

    // A Recycle Bin that refuses: they are in both places, and Ctrl+Z doesn't take back the rename from before.
    go(&mut w, &mut b, &dir, &ALL);
    b.run_rename(vec![rename::Step { from: dir.join("a.png"), to: dir.join("new.png") }], false);
    listed(&mut w, &mut b, &["b.png", "new.png", "raw.cr3"]);
    b.to_bin = |_| Err("no Bin here".into());
    pick(&mut b, &["b.png"]);
    w.tap(&mut b, Key::X, CTRL);
    go(&mut w, &mut b, &other, &[]);
    w.tap(&mut b, Key::V, CTRL);
    listed(&mut w, &mut b, &["b.png"]);
    assert_eq!(b.message, format!("Copied 1 file to {name}. The 1 copied file also stays where it was, on the other disk. Couldn't move b.png: it was copied, and also stays where it was: no Bin here"));
    assert!(!Command::Undo.enabled(&b));
    w.tap(&mut b, Key::Z, CTRL);
    done(&mut b);
    assert_eq!((on_disk(&dir), on_disk(&other)), (["b.png", "new.png", "raw.cr3", "raw.xmp"].map(String::from).into(), vec!["b.png".to_owned()]));
}

/// An undo between two disks takes minutes, and a question that is open by then goes by what is selected.
#[test]
fn an_undo_leaves_the_selection_alone_while_a_question_is_open() {
    for question in [Dialog::Bin, Dialog::Rename] {
        let (home, mut w, mut b) = photos();
        pick(&mut b, &["b.png"]);
        b.act(Act::MoveFiles(home.join("two"), false));
        listed(&mut w, &mut b, &["a.png", "raw.cr3"]);
        let held = gate(&mut b);
        b.act(Act::UndoRename);
        pick(&mut b, &["a.png"]);
        b.act(Act::Ask(question));
        drop(held);
        listed(&mut w, &mut b, &ALL);
        assert_eq!((b.forms.dialog, picked(&b)), (question, vec!["a.png"]));
    }
}

#[test]
fn a_paste_leaves_what_was_chosen_while_it_ran() {
    let (home, mut w, mut b) = photos();
    let two = home.join("two");
    picture(&two.join("c.png"));
    pick(&mut b, &["a.png"]);
    w.tap(&mut b, Key::C, CTRL);
    go(&mut w, &mut b, &two, &["c.png"]);
    let held = gate(&mut b);
    w.tap(&mut b, Key::V, CTRL);
    pick(&mut b, &["c.png"]);
    drop(held);
    listed(&mut w, &mut b, &["a.png", "c.png"]);
    assert_eq!(picked(&b), ["c.png"]);
    b.act(Act::Tag(Edit::Rating(5)));
    settle_files(&mut b);
    assert_eq!(["a.png", "c.png"].map(|n| b.files.tags_of(&two.join(n)).rating), [0, 5]);
}

#[test]
fn a_cut_in_a_folder_that_went_to_the_bin_is_forgotten() {
    let (home, mut w, mut b) = photos();
    let (two, three) = (home.join("two"), home.join("three"));
    picture(&two.join("c.png"));
    go(&mut w, &mut b, &two, &["c.png"]);
    pick(&mut b, &["c.png"]);
    w.tap(&mut b, Key::X, CTRL);
    b.to_bin = |all| all.iter().try_for_each(|p| fs::remove_dir_all(p).map_err(|e| e.to_string()));
    b.act(Act::AskBinFolder(two.clone()));
    b.act(Act::BinFolder);
    assert!(!two.exists(), "{}", b.message);
    // Another folder gets the name, with another photo in it.
    fs::create_dir(&two).unwrap();
    picture(&two.join("c.png"));
    go(&mut w, &mut b, &three, &[]);
    assert!(!pasting(&b));
    w.tap(&mut b, Key::V, CTRL);
    listed(&mut w, &mut b, &[]);
    assert_eq!(on_disk(&two), ["c.png"]);
}

#[test]
fn a_photo_that_takes_the_name_of_a_cut_one_stays() {
    let (home, mut w, mut b) = photos();
    let dir = home.join("in");
    pick(&mut b, &["b.png", "raw.cr3"]);
    w.tap(&mut b, Key::X, CTRL);
    // Another program deletes one, and its name goes to another photo.
    fs::remove_file(dir.join("b.png")).unwrap();
    let other = fs::read(dir.join("a.png")).unwrap();
    b.run_rename(vec![rename::Step { from: dir.join("a.png"), to: dir.join("b.png") }], false);
    go(&mut w, &mut b, &home.join("three"), &[]);
    w.tap(&mut b, Key::V, CTRL);
    until(&mut b, "the paste", |b| !b.moving.is_busy() && names(b).contains(&"raw.cr3"));
    assert_eq!(fs::read(dir.join("b.png")).ok(), Some(other), "it stays");
}

#[test]
fn a_focused_field_keeps_the_keys_while_a_search_is_asked_for() {
    let (_d, _home, mut w, mut b) = desk();
    b.act(Act::Ask(Dialog::Rename));
    b.forms.rename.pattern = "abc{n}".into();
    w.s.click_text(&mut b, "abc");
    assert!(w.s.ctx.memory(|m| m.focused().is_some()));
    b.forms.find = true;
    assert!(w.handed(&mut b, tapped(Key::C, CTRL)).contains(&Event::Copy));
}

/// The same key again, once the job is over, is meant for the photo it was meant for before.
#[test]
fn a_mark_refused_while_files_move_stays_with_its_photo() {
    let (home, mut w, mut b) = photos();
    let (dir, two, three) = (home.join("in"), home.join("two"), home.join("three"));
    picture(&two.join("c.png"));
    let stars = |all: [&Path; 2]| all.map(|p| bridgecraft_core::meta::read(p).unwrap().rating);
    let refused = |w: &mut Window, b: &mut Bridge| {
        b.message.clear();
        w.tap(b, Key::Num5, CTRL);
        assert_eq!(b.message, "Files are still being moved. Try again in a moment.");
    };

    // A paste.
    pick(&mut b, &["a.png"]);
    w.tap(&mut b, Key::C, CTRL);
    go(&mut w, &mut b, &two, &["c.png"]);
    pick(&mut b, &["c.png"]);
    let held = gate(&mut b);
    w.tap(&mut b, Key::V, CTRL);
    refused(&mut w, &mut b);
    drop(held);
    listed(&mut w, &mut b, &["a.png", "c.png"]);
    assert_eq!(picked(&b), ["c.png"]);
    w.tap(&mut b, Key::Num5, CTRL);
    settle_files(&mut b);
    assert_eq!(stars([&two.join("a.png"), &two.join("c.png")]), [0, 5]);

    // An undo.
    go(&mut w, &mut b, &dir, &ALL);
    pick(&mut b, &["a.png"]);
    b.act(Act::MoveFiles(three.clone(), false));
    listed(&mut w, &mut b, &["b.png", "raw.cr3"]);
    pick(&mut b, &["b.png"]);
    let held = gate(&mut b);
    b.act(Act::UndoRename);
    refused(&mut w, &mut b);
    drop(held);
    listed(&mut w, &mut b, &ALL);
    assert_eq!(picked(&b), ["b.png"]);
    w.tap(&mut b, Key::Num5, CTRL);
    settle_files(&mut b);
    assert_eq!(stars([&dir.join("a.png"), &dir.join("b.png")]), [0, 5]);

    // With nothing refused, what arrives is selected.
    go(&mut w, &mut b, &three, &[]);
    let held = gate(&mut b);
    w.tap(&mut b, Key::V, CTRL);
    drop(held);
    listed(&mut w, &mut b, &["a.png"]);
    assert_eq!(picked(&b), ["a.png"]);
}
