//! The Filmstrip view: one photo large, and all of them in a row below it.
use crate::act::Act;
use crate::ahead;
use crate::app::{Bridge, View};
use crate::lang::t;
use crate::theme::color;
use crate::thumbs::PREVIEW;
use crate::views::{GAP, NAME_ROWS, RATING_ROW, SCROLL_BAR};
use crate::widgets::patch_fill;
use bridgecraft_core::pictures::can_show;
use bridgecraft_core::entry::Kind;
use eframe::egui::{self, pos2, vec2, Align2, FontId, Pos2, Rect, ScrollArea, Ui, UiBuilder};
use eframe::egui::scroll_area::{DragScroll, ScrollBarVisibility, ScrollSource};
use std::path::PathBuf;

/// How large the thumbnails are beside those of the grid, and how much of the view the row may take.
const BESIDE_GRID: f32 = 0.75;
const MOST: f32 = 0.4;
const LEAST: f32 = 90.0;

/// The files in sight when the row is scrolled by `from`, of `all` that take `step` each.
fn in_sight(from: f32, wide: f32, step: f32, all: usize) -> std::ops::Range<usize> {
    let last = (((from + wide) / step).ceil().max(0.0) as usize).min(all);
    ((from / step).max(0.0) as usize).min(last)..last
}

/// What the mouse does with the row.
#[derive(Default)]
pub struct Film {
    /// The file that was under it when the button went down.
    under: Option<PathBuf>,
    /// Where the row stays while a file is dragged out of it.
    still: Option<f32>,
    /// What the large view's bar was last centred for: the current file's place, how many there are, and the width.
    pub centred: Option<(usize, usize, f32)>,
    /// Whether the row's scroll bar was held in the frame before.
    bar_held: bool,
}

/// Whether a drag from here to there means the file, and not the row, which slides sideways.
fn lifts(from: Pos2, to: Pos2, row: Rect) -> bool {
    const UP: f32 = 24.0;
    let up = from.y - to.y;
    !row.contains(to) || up > UP && up > (to.x - from.x).abs()
}

/// What the photos to keep were last worked out from.
#[derive(PartialEq)]
pub struct Asked { cursor: usize, version: u64, all_read: bool, shown: Vec<PathBuf>, room: u64, low: bool, arrived: u64, small: Option<u32> }

/// Which photos are made ready before they are asked for, as places from the current one, the nearest first.
const NEAR: [isize; 11] = [1, -1, 2, -2, 3, -3, 4, 5, 6, 7, 8];

impl Bridge {
    /// Whether one photo is shown large, with the keys for that: in review, and here.
    pub fn is_close_up(&self) -> bool { self.review || self.look.view == View::Filmstrip }

    /// Starts with a photo rather than an empty space. Only for the person: an assistant could tell
    /// from it whether a hidden file was selected.
    pub fn start_filmstrip(&mut self) {
        if self.look.view != View::Filmstrip || !self.files.selected.is_empty() { return }
        let first = (0..self.files.shown.len()).find(|&i| self.files.at(i).is_some_and(|e| can_show(e.kind) && !e.hidden));
        if let Some(i) = first { self.act(Act::Pick(i)) }
    }

    pub fn filmstrip_view(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let area = ui.available_rect_before_wrap();
        let side = (self.look.cell * BESIDE_GRID).min(area.height() * MOST).max(LEAST);
        let size = vec2(side, side + if self.look.captions { RATING_ROW + NAME_ROWS + 4.0 } else { 0.0 });
        let (top, row) = area.split_top_bottom_at_y(area.max.y - size.y - SCROLL_BAR);
        self.large_photo(ui, top.with_max_y(top.max.y - GAP), acts);
        self.film(&mut ui.new_child(UiBuilder::new().max_rect(row)), size, acts);
        ui.advance_cursor_after_rect(area);
    }

    fn large_photo(&mut self, ui: &mut Ui, area: Rect, acts: &mut Vec<Act>) {
        let Some(e) = self.files.current().cloned() else {
            ui.painter().text(area.center(), Align2::CENTER_CENTER, t("Select a file to preview it"), FontId::proportional(13.0), color::MUTED);
            return;
        };
        self.reviewed(ui, &e, area, acts);
        self.ready_neighbours();
        self.ready_further(&[]);
        // Which photo it is and how close, as review says in its line.
        let says = Some(self.closeup.says.clone()).filter(|s| !s.is_empty());
        let all: Vec<String> = self.number_text().into_iter().chain(says).collect();
        if all.is_empty() { return }
        let words = ui.painter().layout_no_wrap(all.join("   "), FontId::proportional(13.0), color::TEXT);
        let r = Align2::RIGHT_BOTTOM.anchor_size(area.max - vec2(8.0, 8.0), words.size() + vec2(12.0, 6.0));
        ui.painter().rect_filled(r, 4.0, patch_fill());
        ui.painter().galley(r.min + vec2(6.0, 3.0), words, color::TEXT);
    }

    /// Loads the photos before and after this one early, so that going to them feels instant.
    pub fn ready_neighbours(&mut self) {
        // A browser decodes only a few at a time, so it keeps to one each side.
        if cfg!(target_arch = "wasm32") {
            for at in [self.files.cursor.wrapping_sub(1), self.files.cursor + 1] {
                let Some(e) = self.files.at(at).filter(|e| can_show(e.kind) && !e.online_only) else { continue };
                let p = e.path.clone();
                self.thumbs.get(&p, PREVIEW);
            }
            return;
        }
        let near: Vec<_> = NEAR.iter().filter_map(|&by| self.files.at(self.files.cursor.wrapping_add_signed(by)))
            .filter(|e| can_show(e.kind) && !e.online_only).map(|e| e.path.clone()).collect();
        let in_sight = self.files.current().map(|e| e.path.clone());
        self.thumbs.prepare(in_sight.as_deref(), &near);
    }

    /// Asks for the photos to keep beyond the neighbours: those the photo bar `shown` ahead. Called once
    /// a frame, or one call would take back what another asked for.
    pub fn ready_further(&mut self, shown: &[PathBuf]) {
        if cfg!(target_arch = "wasm32") || self.in_room() { return }
        let (cursor, all_read) = (self.files.cursor, self.is_all_read());
        let now = Asked { cursor, version: self.files.version, all_read, shown: shown.to_vec(), room: self.thumbs.room(), low: self.thumbs.low(), arrived: self.thumbs.arrived(), small: self.thumbs.small };
        // Only when something has changed: it looks at hundreds of files.
        if self.further.as_ref() == Some(&now) { return }
        let files = &self.files;
        // Until every file has been read, the workers leave the processor to that.
        let places = all_read.then(|| ahead::further(cursor, files.shown.len())).into_iter().flatten();
        let further = places.filter_map(|at| files.at(at)).filter(|e| e.kind.is_photo() && can_show(e.kind) && !e.online_only && e.drive.is_none());
        self.thumbs.make_ahead(shown, further.map(|e| e.path.as_path()));
        self.further = Some(now);
    }

    /// Takes back what waits to be kept. What is kept stays, so that coming back is at once.
    pub fn stop_further(&mut self) {
        if self.further.take().is_some() { self.thumbs.take_back() }
    }

    /// The row of thumbnails. Only those in sight are made.
    fn film(&mut self, ui: &mut Ui, size: egui::Vec2, acts: &mut Vec<Act>) {
        // Up and down are one file as well.
        self.look.columns = 1;
        let step = size.x + GAP;
        let row = ui.max_rect();
        let mut to = std::mem::take(&mut self.look.reveal).then(|| (self.files.cursor as f32 * step - (ui.available_width() - size.x) / 2.0).max(0.0));
        if self.look.drag.is_none() { self.film.still = None }
        if let Some(x) = self.film.still { to = Some(x) }
        let mut dragged = vec![];
        let offset = self.slide(ui, "strip", size, to, ScrollBarVisibility::VisibleWhenNeeded, |b, cell, at| b.item(cell, at, size, acts), |b, ui| b.drag_on(ui, &mut dragged));
        acts.append(&mut dragged);
        self.lift(ui, row.with_max_y(row.max.y - SCROLL_BAR), offset, step, acts);
    }

    /// A row that slides sideways. Draws only the files in sight, and gives how far it was slid.
    #[allow(clippy::too_many_arguments)]
    pub fn slide(&mut self, ui: &mut Ui, id: &str, size: egui::Vec2, to: Option<f32>, bar: ScrollBarVisibility, mut each: impl FnMut(&mut Self, &mut Ui, usize), after: impl FnOnce(&mut Self, &mut Ui)) -> f32 {
        let (step, all) = (size.x + GAP, self.files.shown.len());
        // An ordinary wheel only turns up and down.
        ui.style_mut().always_scroll_the_only_direction = true;
        let mut scroll = ScrollArea::horizontal().id_salt(id).auto_shrink(false).scroll_bar_visibility(bar).scroll_source(ScrollSource { drag: DragScroll::Always, ..Default::default() });
        if let Some(x) = to { scroll = scroll.horizontal_scroll_offset(x) }
        // How long the row was before, and how fast it was moving, no longer count. Nor does the speed
        // of a thrown row that is caught by its scroll bar: egui would keep it, and slide on after.
        if to.is_some() || self.film.bar_held {
            let k = &mut ui.spacing_mut().scroll.kinetic;
            (k.rubber_band, k.decay_time) = (false, 0.0);
        }
        let out = scroll.show_viewport(ui, |ui, sight| {
            // With nothing in view there is no gap to take off.
            ui.set_min_size(vec2((all as f32 * step - GAP).max(0.0), size.y));
            let (left, top) = (ui.max_rect().min.x + sight.min.x, ui.max_rect().min.y);
            for at in in_sight(sight.min.x, sight.width(), step, all) {
                // From the edge that is in sight: far along a long row, such numbers aren't exact.
                let x = left + (at as f64 * step as f64 - sight.min.x as f64) as f32;
                let mut cell = ui.new_child(UiBuilder::new().id_salt(at).max_rect(Rect::from_min_size(pos2(x, top), size)));
                each(self, &mut cell, at);
            }
            after(self, ui);
        });
        self.film.bar_held = ui.ctx().read_response(out.id.with(0usize)).is_some_and(|r| r.is_pointer_button_down_on());
        out.state.clamped_offset().x
    }

    /// Dragged out of the row, a file can go to a folder.
    fn lift(&mut self, ui: &Ui, row: Rect, offset: f32, step: f32, acts: &mut Vec<Act>) {
        let (pressed, held, from, to) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down(), i.pointer.press_origin(), i.pointer.latest_pos()));
        // Noted at once: the row may have reached its end, and no longer be under the mouse.
        if pressed { self.film.under = from.filter(|_| ui.rect_contains_pointer(row)).and_then(|p| self.files.at(((p.x - row.min.x + offset) / step) as usize)).map(|e| e.path.clone()) }
        if !held { self.film.under = None }
        let (Some(from), Some(to)) = (from, to) else { return };
        if !self.can_drag() || self.look.drag.is_some() || ui.ctx().dragged_id().is_none() || !lifts(from, to, row) { return }
        let Some(at) = self.film.under.take().and_then(|p| self.files.position(&p)) else { return };
        let Some(e) = self.files.at(at).filter(|e| e.kind != Kind::Folder) else { return };
        if !self.files.selected.contains(&e.path) { acts.push(Act::Pick(at)) }
        self.look.drag = Some(None);
        self.film.still = Some(offset);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sideways_slides_and_out_of_the_row_lifts() {
        let row = Rect::from_min_max(pos2(200.0, 600.0), pos2(1000.0, 780.0));
        let from = pos2(500.0, 700.0);
        for to in [pos2(300.0, 700.0), pos2(300.0, 640.0), pos2(505.0, 690.0), pos2(500.0, 770.0)] { assert!(!lifts(from, to, row), "{to:?}") }
        for to in [pos2(510.0, 660.0), pos2(150.0, 700.0), pos2(700.0, 590.0)] { assert!(lifts(from, to, row), "{to:?}") }
    }

    #[test]
    fn only_what_is_in_sight_is_made() {
        assert_eq!(in_sight(0.0, 400.0, 100.0, 1000), 0..4);
        assert_eq!(in_sight(150.0, 400.0, 100.0, 1000), 1..6);
        // At the end, past it, and pulled further than the start.
        assert_eq!((in_sight(99_800.0, 400.0, 100.0, 1000), in_sight(200_000.0, 400.0, 100.0, 1000), in_sight(-50.0, 400.0, 100.0, 2)), (998..1000, 1000..1000, 0..2));
        assert_eq!(in_sight(0.0, 400.0, 100.0, 0), 0..0);
    }
}
