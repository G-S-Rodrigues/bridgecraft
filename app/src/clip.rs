//! Ctrl+C, Ctrl+X and Ctrl+V. eframe would turn the first two into events of their own and swallow
//! the third when the clipboard holds no text, so that photos could never be pasted. Switched off in
//! `main`, all three arrive as keys, and `hand_on` gives text what is meant for it.
#[cfg(not(target_arch = "wasm32"))]
pub use keys::HandOn;

#[cfg(not(target_arch = "wasm32"))]
mod keys {
    use crate::app::Bridge;
    use eframe::egui::{self, Event, Key, Modifiers, ViewportCommand};

    /// The frames to wait for a pasted text. eframe takes two, and none comes without text.
    const FRAMES: u8 = 3;

    #[derive(Default)]
    pub struct HandOn {
        /// What came after a Ctrl+V into text, and the frames it has waited for that text.
        held: Option<(Vec<Event>, u8)>,
    }

    #[derive(Clone, Copy)]
    enum Means { Copy, Cut, Paste }

    /// The three rules by which egui-winit takes a key press for one of the clipboard's.
    fn means(key: Key, m: Modifiers, windows: bool) -> Option<Means> {
        let own = |k| m.command_only() && key == k;
        if key == Key::Cut || own(Key::X) || windows && m.shift && key == Key::Delete { Some(Means::Cut) }
        else if key == Key::Copy || own(Key::C) || windows && m.ctrl && key == Key::Insert { Some(Means::Copy) }
        else if key == Key::Paste || own(Key::V) || windows && m.shift && key == Key::Insert { Some(Means::Paste) }
        else { None }
    }

    fn press(key: Key, modifiers: Modifiers) -> Event { Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers } }

    impl Bridge {
        /// Before egui sees the input of a frame.
        pub fn hand_on(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput, windows: bool) {
            let mut events = std::mem::take(&mut raw.events);
            if let Some((mut held, frames)) = self.handing.held.take() {
                // The text goes first, and what was typed after Ctrl+V right behind it.
                if let Some(at) = events.iter().position(|e| matches!(e, Event::Paste(_))) {
                    raw.events.push(events.remove(at));
                } else if frames + 1 < FRAMES {
                    held.append(&mut events);
                    self.handing.held = Some((held, frames + 1));
                    return ctx.request_repaint();
                }
                held.append(&mut events);
                events = held;
            }
            let field = ctx.memory(|m| m.focused().is_some());
            let label = ctx.with_plugin::<egui::text_selection::LabelSelectionState, _>(|s| s.has_selection()).unwrap_or(false);
            let mut finding = false;
            let mut events = events.into_iter();
            while let Some(e) = events.next() {
                let Event::Key { key, pressed, modifiers, .. } = e else { raw.events.push(e); continue };
                if !pressed {
                    // The press may have become C, X or V, which would then count as held for good.
                    let other = matches!(key, Key::Insert | Key::Copy | Key::Cut | Key::Paste);
                    raw.events.push(e);
                    if other { raw.events.extend([Key::C, Key::X, Key::V].map(|key| Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers })) }
                    continue;
                }
                finding |= key == Key::F && modifiers.command;
                let Some(means) = means(key, modifiers, windows) else { raw.events.push(e); continue };
                // Right after Ctrl+F they are meant for the search field, which gets the keyboard a frame or two later.
                // The large view has no search box, so there `find` only waits for it to be left.
                if self.forms.find && !self.review || finding { continue }
                // Shift+Delete does nothing outside text, as ever. The others become the three keys.
                let as_key = |wanted: Key| (key != Key::Delete).then(|| if key == wanted { e.clone() } else { press(wanted, Modifiers::COMMAND) });
                match means {
                    Means::Copy if field || label => raw.events.push(Event::Copy),
                    Means::Cut if field || label => raw.events.push(Event::Cut),
                    // A label can't take text.
                    Means::Paste if field => {
                        ctx.send_viewport_cmd(ViewportCommand::RequestPaste);
                        self.handing.held = Some((events.collect(), 0));
                        return ctx.request_repaint();
                    }
                    Means::Copy => raw.events.extend(as_key(Key::C)),
                    Means::Cut => raw.events.extend(as_key(Key::X)),
                    Means::Paste => raw.events.extend(as_key(Key::V)),
                }
            }
        }
    }
}
