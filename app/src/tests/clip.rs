//! Ctrl+C, Ctrl+X and Ctrl+V, as they reach the program.
use super::*;
use egui::{Event, Key, Modifiers, OutputCommand, ViewportCommand};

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
